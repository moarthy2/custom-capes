use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::cache;
use crate::config;
use crate::identity;
use crate::index::Index;
use crate::native;
use crate::net;
use crate::png;
use crate::runtime::{Runtime, lock};

static PREPARE: Mutex<()> = Mutex::new(());

pub enum Job {
    Init(PathBuf),
    Refresh(PathBuf, Option<u128>),
    Index,
    Cape(String),
}

pub struct WorkerPool {
    queue: Arc<(Mutex<VecDeque<Job>>, Condvar)>,
}

impl WorkerPool {
    pub fn new(threads: usize, runtime: Arc<Mutex<Runtime>>) -> Self {
        let queue = Arc::new((Mutex::new(VecDeque::new()), Condvar::new()));
        for number in 0..threads.max(1) {
            let queue = Arc::clone(&queue);
            let runtime = Arc::clone(&runtime);
            let _ = std::thread::Builder::new()
                .name(format!("custom-capes-{number}"))
                .spawn(move || {
                    loop {
                        let job = {
                            let (lock, ready) = &*queue;
                            let mut jobs = lock.lock().unwrap_or_else(|poison| poison.into_inner());
                            while jobs.is_empty() {
                                jobs = ready
                                    .wait(jobs)
                                    .unwrap_or_else(|poison| poison.into_inner());
                            }
                            jobs.pop_front()
                        };
                        match job {
                            Some(Job::Init(instance_dir)) => process_init(&runtime, instance_dir),
                            Some(Job::Refresh(instance_dir, uuid)) => {
                                process_refresh(&runtime, instance_dir, uuid)
                            }
                            Some(Job::Index) => process_index(&runtime),
                            Some(Job::Cape(hash)) => process_cape(&runtime, &hash),
                            None => {}
                        }
                    }
                });
        }
        Self { queue }
    }

    pub fn submit(&self, job: Job) {
        let (lock, ready) = &*self.queue;
        let mut jobs = lock.lock().unwrap_or_else(|poison| poison.into_inner());
        jobs.push_back(job);
        ready.notify_one();
    }
}

fn process_init(runtime: &Arc<Mutex<Runtime>>, instance_dir: PathBuf) {
    let config = config::load_or_default(&instance_dir);
    let root = cache::root(&instance_dir);
    let disk_index = cache::read_index(&root);
    let etag = cache::read_etag(&root);
    {
        let mut runtime = lock(runtime);
        runtime.configure(instance_dir.clone(), config);
        if runtime.index.is_none() {
            runtime.index = disk_index;
        }
        if runtime.index_etag.is_none() {
            runtime.index_etag = etag;
        }
    }
    refresh_index(runtime);
    process_cleanup(runtime);
    prepare_native(runtime, &instance_dir, None);
}

fn process_refresh(runtime: &Arc<Mutex<Runtime>>, instance_dir: PathBuf, uuid: Option<u128>) {
    {
        let mut runtime = lock(runtime);
        let config = config::load_or_default(&instance_dir);
        runtime.configure(instance_dir.clone(), config);
    }
    refresh_index(runtime);
    prepare_native(runtime, &instance_dir, uuid);
}

fn prepare_native(
    runtime: &Arc<Mutex<Runtime>>,
    instance_dir: &std::path::Path,
    uuid: Option<u128>,
) {
    let _prepare = PREPARE.lock().unwrap_or_else(|poison| poison.into_inner());
    let (root, base, mirror) = {
        let runtime = lock(runtime);
        (
            runtime.cache_root.clone(),
            runtime.base_url.clone(),
            runtime.mirror_url.clone(),
        )
    };
    let Some(root) = root else {
        crate::finish_native(Ok(None), instance_dir, uuid);
        return;
    };
    if let Some(hash) = native::wanted_hash(instance_dir, uuid) {
        ensure_cape(&root, &base, &mirror, &hash);
    }
    let installed = native::install(instance_dir, uuid);
    crate::finish_native(installed, instance_dir, uuid);
}

fn ensure_cape(root: &std::path::Path, base: &str, mirror: &str, hash: &str) {
    if let Some(bytes) = cache::read_cape(root, hash) {
        if png::decode_cape(&bytes, hash).is_ok() {
            return;
        }
        cache::remove_cape(root, hash);
    }
    match fetch_cape(base, mirror, hash) {
        Ok(bytes) => {
            if let Err(error) = cache::write_cape(root, hash, &bytes) {
                eprintln!("[custom_capes] could not cache cape {hash}: {error}");
            }
        }
        Err(error) => eprintln!("[custom_capes] cape fetch failed for {hash}: {error}"),
    }
}

fn process_index(runtime: &Arc<Mutex<Runtime>>) {
    let now = Instant::now();
    let (instance_dir, base, mirror, etag) = {
        let mut runtime = lock(runtime);
        if runtime.index_in_flight {
            return;
        }
        runtime.index_in_flight = true;
        runtime.index_last_attempt = Some(now);
        let instance_dir = runtime.instance_dir.clone();
        if let Some(dir) = &instance_dir {
            let config = config::load_or_default(dir);
            runtime.configure(dir.clone(), config);
        }
        (
            instance_dir,
            runtime.base_url.clone(),
            runtime.mirror_url.clone(),
            if runtime.index.is_some() {
                runtime.index_etag.clone()
            } else {
                None
            },
        )
    };
    let Some(instance_dir) = instance_dir else {
        lock(runtime).index_in_flight = false;
        return;
    };
    let root = cache::root(&instance_dir);
    match fetch_index(&base, &mirror, etag.as_deref()) {
        Ok(Fetched::NotModified) => {
            let mut runtime = lock(runtime);
            runtime.index_succeeded(now);
            runtime.index_in_flight = false;
        }
        Ok(Fetched::Index(index, etag)) => {
            if let Err(error) = cache::write_index(&root, &index, etag.as_deref()) {
                eprintln!("[custom_capes] could not cache index: {error}");
            }
            let mut runtime = lock(runtime);
            runtime.index = Some(index);
            runtime.index_etag = etag;
            runtime.resolved.clear();
            runtime.index_succeeded(now);
            runtime.index_in_flight = false;
        }
        Err(error) => {
            let mut runtime = lock(runtime);
            runtime.index_failed(now);
            runtime.index_in_flight = false;
            eprintln!("[custom_capes] index fetch failed: {error}");
        }
    }
}

fn process_cape(runtime: &Arc<Mutex<Runtime>>, hash: &str) {
    if !identity::is_valid_hash16(hash) {
        lock(runtime).in_flight.remove(hash);
        return;
    }
    let now = Instant::now();
    let (root, base, mirror) = {
        let mut runtime = lock(runtime);
        if runtime.textures.contains(hash) {
            runtime.in_flight.remove(hash);
            return;
        }
        if runtime.negative_wait(hash, now) {
            runtime.in_flight.remove(hash);
            return;
        }
        (
            runtime.cache_root.clone(),
            runtime.base_url.clone(),
            runtime.mirror_url.clone(),
        )
    };
    let Some(root) = root else {
        lock(runtime).in_flight.remove(hash);
        return;
    };

    if let Some(bytes) = cache::read_cape(&root, hash) {
        match png::decode_cape(&bytes, hash) {
            Ok(rgba) => {
                let mut runtime = lock(runtime);
                runtime.textures.insert(hash.to_owned(), rgba);
                runtime.in_flight.remove(hash);
                runtime.cape_succeeded(hash);
                return;
            }
            Err(error) => {
                cache::remove_cape(&root, hash);
                eprintln!("[custom_capes] discarding cached cape {hash}: {error}");
            }
        }
    }

    match fetch_cape(&base, &mirror, hash) {
        Ok(bytes) => {
            if let Err(error) = cache::write_cape(&root, hash, &bytes) {
                eprintln!("[custom_capes] could not cache cape {hash}: {error}");
            }
            match png::decode_cape(&bytes, hash) {
                Ok(rgba) => {
                    let mut runtime = lock(runtime);
                    runtime.textures.insert(hash.to_owned(), rgba);
                    runtime.in_flight.remove(hash);
                    runtime.cape_succeeded(hash);
                }
                Err(error) => {
                    let mut runtime = lock(runtime);
                    runtime.in_flight.remove(hash);
                    runtime.cape_failed(hash, now);
                    eprintln!("[custom_capes] invalid cape {hash}: {error}");
                }
            }
        }
        Err(error) => {
            let mut runtime = lock(runtime);
            runtime.in_flight.remove(hash);
            runtime.cape_failed(hash, now);
            eprintln!("[custom_capes] cape fetch failed for {hash}: {error}");
        }
    }
}

fn process_cleanup(runtime: &Arc<Mutex<Runtime>>) {
    let root = {
        let runtime = lock(runtime);
        runtime.cache_root.clone()
    };
    let Some(root) = root else {
        return;
    };
    let removed = cache::cleanup(&root, Duration::from_secs(30 * 24 * 60 * 60));
    if removed > 0 {
        eprintln!("[custom_capes] removed {removed} old capes");
    }
    lock(runtime).cleanup_done = true;
}

enum Fetched {
    NotModified,
    Index(Index, Option<String>),
}

fn fetch_index(base: &str, mirror: &str, etag: Option<&str>) -> Result<Fetched, String> {
    match fetch_index_one(base, etag) {
        Ok(fetched) => Ok(fetched),
        Err(base_error) => match fetch_index_one(mirror, etag) {
            Ok(fetched) => Ok(fetched),
            Err(mirror_error) => Err(format!("{base_error}; mirror: {mirror_error}")),
        },
    }
}

fn fetch_index_one(base: &str, etag: Option<&str>) -> Result<Fetched, String> {
    let url = net::join(base, "index.json").ok_or_else(|| "invalid base URL".to_owned())?;
    let response = net::fetch(&url, net::INDEX_MAX, etag).map_err(|error| error.to_string())?;
    if response.status == 304 {
        return Ok(Fetched::NotModified);
    }
    let index = Index::from_json(&response.body).map_err(|error| error.to_string())?;
    Ok(Fetched::Index(index, response.etag))
}

fn fetch_cape(base: &str, mirror: &str, hash: &str) -> Result<Vec<u8>, String> {
    let path = format!("capes/{hash}.png");
    let mut errors = Vec::new();
    for base in [base, mirror] {
        let Some(url) = net::join(base, &path) else {
            errors.push("invalid base URL".to_owned());
            continue;
        };
        match net::fetch(&url, net::CAPE_MAX, None) {
            Ok(response) => match png::decode_cape(&response.body, hash) {
                Ok(_) => return Ok(response.body),
                Err(error) => errors.push(format!("{url}: {error}")),
            },
            Err(error) => errors.push(format!("{url}: {error}")),
        }
    }
    Err(errors.join("; "))
}

fn refresh_index(runtime: &Arc<Mutex<Runtime>>) {
    process_index(runtime);
}

#[cfg(test)]
mod tests {
    use super::{Fetched, fetch_cape, fetch_index};
    use crate::png as cape_png;
    use crate::sha256;

    #[test]
    fn index_fetch_rejects_bad_base() {
        assert!(fetch_index("http://example.com/", "http://example.com/", None).is_err());
    }

    #[test]
    fn cape_fetch_rejects_bad_base() {
        assert!(
            fetch_cape(
                "http://example.com/",
                "http://example.com/",
                "0123456789abcdef"
            )
            .is_err()
        );
    }

    #[test]
    fn cape_fetch_can_decode_a_valid_png() {
        let bytes = make_png();
        let hash = sha256::hash16(&bytes);
        assert_eq!(
            cape_png::decode_cape(&bytes, &hash).unwrap().len(),
            64 * 64 * 4
        );
    }

    #[test]
    #[ignore = "requires a deployed registry; set CUSTOM_CAPES_LIVE_BASE and CUSTOM_CAPES_LIVE_CAPE"]
    fn live_registry_round_trip() {
        let base = std::env::var("CUSTOM_CAPES_LIVE_BASE").expect("CUSTOM_CAPES_LIVE_BASE");
        let mirror = std::env::var("CUSTOM_CAPES_LIVE_MIRROR").unwrap_or_else(|_| base.clone());
        let hash = std::env::var("CUSTOM_CAPES_LIVE_CAPE").expect("CUSTOM_CAPES_LIVE_CAPE");
        let index = match fetch_index(&base, &mirror, None).expect("index fetch") {
            Fetched::Index(index, _) => index,
            Fetched::NotModified => panic!("fresh live request returned 304"),
        };
        let hash = hash.to_ascii_lowercase();
        assert!(
            index.uuids.values().any(|value| value == &hash)
                || index.names.values().any(|value| value == &hash)
        );
        let bytes = fetch_cape(&base, &mirror, &hash).expect("cape fetch");
        assert_eq!(
            cape_png::decode_cape(&bytes, &hash).unwrap().len(),
            64 * 64 * 4
        );
    }

    fn make_png() -> Vec<u8> {
        let mut bytes = Vec::new();
        {
            let mut encoder = ::png::Encoder::new(&mut bytes, 64, 32);
            encoder.set_color(::png::ColorType::Rgba);
            encoder.set_depth(::png::BitDepth::Eight);
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(&vec![255u8; 64 * 32 * 4]).unwrap();
        }
        bytes
    }
}
