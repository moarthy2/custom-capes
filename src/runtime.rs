use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::cache;
use crate::config::Config;
use crate::index::Index;
use crate::lru::Lru;

const INDEX_REFRESH: Duration = Duration::from_secs(30 * 60);
const TEXTURE_CAPACITY: usize = 256;

#[derive(Clone, Debug)]
pub struct Cape {
    pub hash: Arc<str>,
    pub location: Arc<str>,
}

pub struct Runtime {
    pub config: Config,
    pub base_url: String,
    pub mirror_url: String,
    pub index: Option<Index>,
    pub index_etag: Option<String>,
    pub index_last_attempt: Option<Instant>,
    pub index_last_success: Option<Instant>,
    pub index_attempts: u32,
    pub index_next_attempt: Option<Instant>,
    pub index_in_flight: bool,
    pub resolved: HashMap<u128, (String, Option<Cape>)>,
    pub textures: Lru,
    pub dynamic_capes: HashMap<String, mod_api::Identifier>,
    pub in_flight: HashSet<String>,
    pub negative: HashMap<String, Negative>,
    pub instance_dir: Option<PathBuf>,
    pub cache_root: Option<PathBuf>,
    pub cleanup_done: bool,
}

pub struct Negative {
    pub attempts: u32,
    pub next: Instant,
}

impl Runtime {
    pub fn new() -> Self {
        let config = Config::default();
        Self {
            base_url: config.base_url.clone(),
            mirror_url: config.mirror_url.clone(),
            config,
            index: None,
            index_etag: None,
            index_last_attempt: None,
            index_last_success: None,
            index_attempts: 0,
            index_next_attempt: None,
            index_in_flight: false,
            resolved: HashMap::new(),
            textures: Lru::new(TEXTURE_CAPACITY),
            dynamic_capes: HashMap::new(),
            in_flight: HashSet::new(),
            negative: HashMap::new(),
            instance_dir: None,
            cache_root: None,
            cleanup_done: false,
        }
    }

    pub fn configure(&mut self, instance_dir: PathBuf, config: Config) {
        if self.config != config {
            self.resolved.clear();
        }
        self.base_url = config.base_url.clone();
        self.mirror_url = config.mirror_url.clone();
        self.config = config;
        self.cache_root = Some(cache::root(&instance_dir));
        self.instance_dir = Some(instance_dir);
    }

    pub fn resolve(&mut self, uuid: u128, name: &str) -> Option<Cape> {
        if let Some((cached_name, cape)) = self.resolved.get(&uuid)
            && cached_name == name
        {
            return cape.clone();
        }
        let hash = self
            .index
            .as_ref()?
            .resolve(uuid, name, self.config.name_fallback)
            .map(Arc::<str>::from);
        let cape = hash.map(|hash| Cape {
            location: Arc::from(format!("capes/cc-{hash}")),
            hash,
        });
        self.resolved.insert(uuid, (name.to_owned(), cape.clone()));
        cape
    }

    pub fn due_index(&mut self, now: Instant) -> bool {
        if self.cache_root.is_none() || self.index_in_flight {
            return false;
        }
        if let Some(next) = self.index_next_attempt {
            if next > now {
                return false;
            }
        } else if self
            .index_last_attempt
            .is_some_and(|last| now.duration_since(last) < INDEX_REFRESH)
        {
            return false;
        }
        self.index_last_attempt = Some(now);
        true
    }

    pub fn index_failed(&mut self, now: Instant) {
        self.index_attempts = self.index_attempts.saturating_add(1);
        self.index_next_attempt = Some(now + backoff(self.index_attempts));
    }

    pub fn index_succeeded(&mut self, now: Instant) {
        self.index_attempts = 0;
        self.index_next_attempt = None;
        self.index_last_success = Some(now);
    }

    pub fn negative_wait(&self, hash: &str, now: Instant) -> bool {
        self.negative
            .get(hash)
            .is_some_and(|negative| negative.next > now)
    }

    pub fn cape_failed(&mut self, hash: &str, now: Instant) {
        let attempts = self
            .negative
            .get(hash)
            .map_or(1, |negative| negative.attempts.saturating_add(1));
        self.negative.insert(
            hash.to_owned(),
            Negative {
                attempts,
                next: now + backoff(attempts),
            },
        );
    }

    pub fn cape_succeeded(&mut self, hash: &str) {
        self.negative.remove(hash);
    }
}

pub fn lock(runtime: &Arc<Mutex<Runtime>>) -> MutexGuard<'_, Runtime> {
    runtime.lock().unwrap_or_else(|poison| poison.into_inner())
}

fn backoff(attempts: u32) -> Duration {
    match attempts {
        0 | 1 => Duration::from_secs(60),
        2 => Duration::from_secs(5 * 60),
        _ => Duration::from_secs(30 * 60),
    }
}

#[cfg(test)]
mod tests {
    use super::Runtime;
    use crate::config::Config;
    use crate::index::Index;
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    #[test]
    fn index_refresh_is_due_at_start_and_after_thirty_minutes() {
        let mut runtime = Runtime::new();
        runtime.cache_root = Some(std::path::PathBuf::from("/tmp/custom-capes"));
        let now = Instant::now();
        assert!(runtime.due_index(now));
        assert!(!runtime.due_index(now));
        assert!(runtime.due_index(now + Duration::from_secs(30 * 60)));
    }

    #[test]
    fn resolved_capes_are_cached_and_config_change_clears_them() {
        let mut runtime = Runtime::new();
        let mut index = Index::empty();
        index
            .names
            .insert("steve".into(), "0123456789abcdef".into());
        runtime.index = Some(index);
        let first = runtime.resolve(1, "Steve").unwrap();
        assert_eq!(first.hash.as_ref(), "0123456789abcdef");
        assert_eq!(first.location.as_ref(), "capes/cc-0123456789abcdef");
        runtime.index = None;
        assert_eq!(
            runtime.resolve(1, "Steve").unwrap().hash.as_ref(),
            "0123456789abcdef"
        );
        let config = Config {
            base_url: "https://example.com/".into(),
            ..Config::default()
        };
        runtime.configure(PathBuf::from("/tmp/custom-capes"), config);
        assert!(runtime.resolve(1, "Steve").is_none());
    }

    #[test]
    fn failures_back_off() {
        let mut runtime = Runtime::new();
        runtime.cache_root = Some(std::path::PathBuf::from("/tmp/custom-capes"));
        let now = Instant::now();
        assert!(runtime.due_index(now));
        runtime.index_failed(now);
        assert!(!runtime.due_index(now + Duration::from_secs(30)));
        assert!(runtime.due_index(now + Duration::from_secs(61)));
        runtime.index_failed(now + Duration::from_secs(61));
        assert!(!runtime.due_index(now + Duration::from_secs(61 + 60)));
        runtime.cape_failed("0123456789abcdef", now);
        assert!(runtime.negative_wait("0123456789abcdef", now));
        assert!(!runtime.negative_wait("0123456789abcdef", now + Duration::from_secs(61)));
        runtime.cape_succeeded("0123456789abcdef");
        assert!(!runtime.negative_wait("0123456789abcdef", now));
    }
}
