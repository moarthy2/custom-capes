//! Client-side custom capes from a public GitHub registry.

mod cache;
mod config;
mod identity;
mod index;
mod lru;
mod md5;
mod net;
mod png;
mod runtime;
mod sha256;
mod worker;

use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

use mod_api::{
    ClientHost, ClientLevelLoadEvent, ClientReloadHost, ClientResourcesReloadedEvent,
    ClientSetupContext, ClientSetupEvent, ClientTickPostEvent, Hooks, PlayerCapeOverride,
    ResolvePlayerCapeEvent,
};

pub use runtime::Cape;
use runtime::{Runtime, lock};
use worker::{Job, WorkerPool};

pub const MOD_ID: &str = "custom_capes";

static INIT: OnceLock<()> = OnceLock::new();
static RUNTIME: OnceLock<Arc<Mutex<Runtime>>> = OnceLock::new();
static POOL: OnceLock<WorkerPool> = OnceLock::new();

#[derive(Default)]
struct CustomCapes;

#[mod_api::sunrise_mod]
impl Hooks for CustomCapes {
    fn client_setup(&self, host: &mut dyn ClientSetupContext, _event: &mut ClientSetupEvent) {
        if !host.on(MOD_ID) {
            return;
        }
        let Some(dir) = config::instance_dir() else {
            return;
        };
        initialize(dir);
    }

    fn client_level_load(&self, host: &mut dyn ClientHost, _event: &mut ClientLevelLoadEvent<'_>) {
        if !host.on(MOD_ID) {
            return;
        }
        let instance_dir = host.instance_dir();
        initialize(instance_dir.clone());
        submit(Job::Refresh(instance_dir));
    }

    fn client_tick_post(&self, host: &mut dyn ClientHost, _event: &mut ClientTickPostEvent) {
        if !host.on(MOD_ID) {
            return;
        }
        if INIT.get().is_none() {
            initialize(host.instance_dir());
        }
        tick();
        ensure_dynamic_capes(host);
    }

    fn resolve_player_cape(&self, host: &dyn ClientHost, event: &mut ResolvePlayerCapeEvent<'_>) {
        if !host.on(MOD_ID) {
            return;
        }
        let Some(cape) = cape_for(event.uuid, event.player.name, event.player.local) else {
            return;
        };
        let Some(runtime) = RUNTIME.get() else {
            return;
        };
        let id = lock(runtime).dynamic_capes.get(cape.hash.as_ref()).cloned();
        if let Some(id) = id {
            *event.cape = Some(PlayerCapeOverride::new(id));
        }
    }

    fn client_resources_reloaded(
        &self,
        _context: &dyn ClientReloadHost,
        _event: &mut ClientResourcesReloadedEvent,
    ) {
        if let Some(runtime) = RUNTIME.get() {
            lock(runtime).dynamic_capes.clear();
        }
    }
}

pub fn initialize(instance_dir: PathBuf) {
    if INIT.get().is_some() {
        return;
    }
    let runtime = Arc::new(Mutex::new(Runtime::new()));
    let pool = WorkerPool::new(2, Arc::clone(&runtime));
    if INIT.set(()).is_err() {
        return;
    }
    let _ = RUNTIME.set(runtime);
    let _ = POOL.set(pool);
    submit(Job::Init(instance_dir));
}

pub fn ensure_dynamic_capes(host: &mut dyn ClientHost) {
    let Some(runtime) = RUNTIME.get() else {
        return;
    };
    let stale: Vec<(String, mod_api::Identifier)> = {
        let runtime = lock(runtime);
        runtime
            .dynamic_capes
            .iter()
            .filter(|(hash, _)| !runtime.textures.contains(hash.as_str()))
            .map(|(hash, id)| (hash.clone(), id.clone()))
            .collect()
    };
    for (hash, id) in stale {
        let _ = host.release_dynamic_texture(&id);
        lock(runtime).dynamic_capes.remove(&hash);
    }
    let entries: Vec<(String, Vec<u8>)> = {
        let runtime = lock(runtime);
        runtime
            .textures
            .iter()
            .filter(|(hash, _)| !runtime.dynamic_capes.contains_key(*hash))
            .map(|(hash, rgba)| (hash.to_owned(), rgba.clone()))
            .collect()
    };
    for (hash, rgba) in entries {
        let text = format!("{MOD_ID}:{hash}");
        let Ok(id) = mod_api::Identifier::parse(&text) else {
            continue;
        };
        match host.create_dynamic_texture(&id, 64, 64, 1, &rgba) {
            Ok(()) | Err(mod_api::DynamicTextureError::NameTaken) => {
                lock(runtime).dynamic_capes.insert(hash, id);
            }
            Err(mod_api::DynamicTextureError::Unavailable) => {}
            Err(error) => eprintln!("[custom_capes] could not create cape texture {hash}: {error}"),
        }
    }
}

pub fn tick() {
    let Some(runtime) = RUNTIME.get() else {
        return;
    };
    let due = {
        let mut runtime = lock(runtime);
        runtime.due_index(std::time::Instant::now())
    };
    if due {
        submit(Job::Index);
    }
}

pub fn cape_for(uuid: u128, name: &str, is_local: bool) -> Option<Cape> {
    let runtime = RUNTIME.get()?;
    let mut runtime = lock(runtime);
    if !runtime.config.enabled {
        return None;
    }
    if is_local && !runtime.config.show_own_cape {
        return None;
    }
    if !is_local && !runtime.config.show_others_capes {
        return None;
    }
    if runtime.config.prefer_official_cape {
        return None;
    }
    let cape = runtime.resolve(uuid, name)?;
    if runtime.textures.contains(cape.hash.as_ref()) {
        return Some(cape);
    }
    if runtime.negative_wait(cape.hash.as_ref(), std::time::Instant::now()) {
        return None;
    }
    let hash = cape.hash.to_string();
    if runtime.in_flight.insert(hash.clone()) {
        drop(runtime);
        submit(Job::Cape(hash));
    }
    None
}

fn submit(job: Job) {
    if let Some(pool) = POOL.get() {
        pool.submit(job);
    }
}
