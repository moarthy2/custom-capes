use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::config::{self, NameFallback};
use crate::identity;
use crate::index::Index;
use crate::{cache, sha256};

const PROFILE_MIGRATION: &str = "profiles-v2.pruned";

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Provider {
    #[default]
    Microsoft,
    Ely,
}

#[derive(Debug, Deserialize)]
struct AccountEntry {
    #[serde(default)]
    provider: Provider,
    uuid: String,
    name: String,
}

impl AccountEntry {
    fn key(&self) -> Option<String> {
        let uuid = identity::normalize_uuid_key(&self.uuid)?;
        Some(match self.provider {
            Provider::Microsoft => uuid,
            Provider::Ely => format!("ely{uuid}"),
        })
    }

    fn uuid(&self) -> Option<u128> {
        let uuid = identity::normalize_uuid_key(&self.uuid)?;
        u128::from_str_radix(&uuid, 16).ok()
    }

    fn active(&self) -> Option<Active> {
        Some(Active {
            key: self.key()?,
            uuid: self.uuid()?,
            name: Some(self.name.trim().to_owned()).filter(|name| !name.is_empty()),
        })
    }
}

#[derive(Debug, Default, Deserialize)]
struct AccountsFile {
    #[serde(default)]
    accounts: Vec<AccountEntry>,
    #[serde(default)]
    selected: Option<String>,
    #[serde(default)]
    offline: Vec<String>,
    #[serde(default)]
    offline_selected: Option<String>,
}

impl AccountsFile {
    fn active(&self) -> Option<Active> {
        if let Some(selected) = self.selected.as_deref().map(str::trim)
            && let Some(account) = self.accounts.iter().find(|account| {
                account
                    .key()
                    .is_some_and(|key| key.eq_ignore_ascii_case(selected))
            })
        {
            return account.active();
        }
        let name = self.offline_selected.as_deref()?.trim();
        if name.is_empty() || !self.offline.iter().any(|known| known == name) {
            return None;
        }
        Some(Active {
            key: format!("offline:{name}"),
            uuid: identity::offline_uuid(name),
            name: Some(name.to_owned()),
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Active {
    key: String,
    uuid: u128,
    name: Option<String>,
}

pub fn instance_dir() -> Option<PathBuf> {
    if let Some(home) = std::env::var_os("HORIZON_HOME") {
        let home = PathBuf::from(home);
        if home.is_dir() {
            return Some(home);
        }
    }
    let cwd = std::env::current_dir().ok()?;
    (cwd.join("horizon-skins.json").is_file() || cwd.join("options.txt").is_file()).then_some(cwd)
}

pub fn install(dir: &Path, uuid: Option<u128>) -> Result<Option<String>, String> {
    let config = config::load_or_default(dir);
    if !config.enabled || !config.show_own_cape || config.prefer_official_cape {
        return Ok(None);
    }
    let Some(active) = active_profile(dir, uuid) else {
        return Ok(None);
    };
    let root = cache::root(dir);
    migrate_profiles(dir, &root)?;
    let index = cache::read_index(&root);
    let hash = index
        .as_ref()
        .and_then(|index| resolve_hash(index, &active, config.name_fallback));
    let profiles = read_profiles(dir)?;
    if profile_hidden(&profiles, &active) {
        return Ok(None);
    }
    let Some(hash) = hash else {
        return Ok(None);
    };
    let Some(bytes) = cache::read_cape(&root, &hash) else {
        return Ok(None);
    };
    let id = sha256::hex(sha256::sha256(&bytes));
    write_image(dir, &id, &bytes)?;
    write_choice(dir, &id, &active)?;
    Ok(Some(id))
}

pub fn wanted_hash(dir: &Path, uuid: Option<u128>) -> Option<String> {
    let config = config::load_or_default(dir);
    if !config.enabled || !config.show_own_cape || config.prefer_official_cape {
        return None;
    }
    let active = active_profile(dir, uuid)?;
    let root = cache::root(dir);
    let index = cache::read_index(&root)?;
    resolve_hash(&index, &active, config.name_fallback)
}

pub fn local_hidden(dir: &Path, uuid: Option<u128>) -> bool {
    let Some(active) = active_profile(dir, uuid) else {
        return false;
    };
    let profiles = read_profiles(dir).unwrap_or_default();
    profile_hidden(&profiles, &active)
}

fn profile_hidden(profiles: &Map<String, Value>, active: &Active) -> bool {
    profiles
        .get(&active.key)
        .and_then(|entry| entry.get("cape"))
        .and_then(Value::as_str)
        == Some("hidden")
}

fn active_profile(dir: &Path, uuid: Option<u128>) -> Option<Active> {
    if let Some(active) = read_accounts(dir).and_then(|accounts| accounts.active())
        && uuid.is_none_or(|hint| hint == active.uuid)
    {
        return Some(active);
    }
    active_from_hint(dir, uuid?)
}

fn active_from_hint(dir: &Path, uuid: u128) -> Option<Active> {
    let profiles = read_profiles(dir).ok()?;
    for key in [format!("ely{uuid:032x}"), format!("{uuid:032x}")] {
        if profiles.contains_key(&key) {
            return Some(Active {
                key,
                uuid,
                name: None,
            });
        }
    }
    for key in profiles.keys() {
        let Some(name) = key.strip_prefix("offline:") else {
            continue;
        };
        if identity::offline_uuid(name) == uuid {
            return Some(Active {
                key: key.clone(),
                uuid,
                name: Some(name.to_owned()),
            });
        }
    }
    for name in local_names(dir) {
        if identity::offline_uuid(&name) == uuid {
            let key = offline_key(&profiles, &name).unwrap_or_else(|| format!("offline:{name}"));
            return Some(Active {
                key,
                uuid,
                name: Some(name),
            });
        }
    }
    None
}

fn offline_key(profiles: &Map<String, Value>, name: &str) -> Option<String> {
    let wanted = format!("offline:{name}");
    if profiles.contains_key(&wanted) {
        return Some(wanted);
    }
    profiles
        .keys()
        .find(|key| key.eq_ignore_ascii_case(&wanted))
        .cloned()
}

fn accounts_paths(dir: &Path) -> Vec<PathBuf> {
    let mut paths = vec![
        dir.join("accounts").join("accounts.json"),
        dir.join("accounts.json"),
    ];
    if let Some(private) = std::env::var_os("HORIZON_PRIVATE").filter(|home| !home.is_empty()) {
        paths.push(
            PathBuf::from(private)
                .join("accounts")
                .join("accounts.json"),
        );
    }
    paths
}

fn read_accounts(dir: &Path) -> Option<AccountsFile> {
    for path in accounts_paths(dir) {
        let Ok(bytes) = std::fs::read(path) else {
            continue;
        };
        if let Ok(accounts) = serde_json::from_slice(&bytes) {
            return Some(accounts);
        }
    }
    None
}

fn resolve_hash(index: &Index, active: &Active, fallback: NameFallback) -> Option<String> {
    if let Some(hash) = index.uuids.get(&format!("{:032x}", active.uuid)) {
        return Some(hash.clone());
    }
    let name = active.name.as_deref()?;
    let name = identity::normalize_name(name)?;
    if fallback == NameFallback::OfflineOnly && active.uuid != identity::offline_uuid(name.as_str())
    {
        return None;
    }
    index.names.get(&name).cloned()
}

fn local_names(dir: &Path) -> Vec<String> {
    let mut names = Vec::new();
    if let Ok(text) = std::fs::read_to_string(dir.join("horizon-player.txt")) {
        for line in text.lines() {
            if let Some(name) = line.strip_prefix("name:") {
                push_name(&mut names, name);
            }
        }
    }
    if let Ok(bytes) = std::fs::read(dir.join("android-launcher.json"))
        && let Ok(value) = serde_json::from_slice::<Value>(&bytes)
        && let Some(name) = value.get("name").and_then(Value::as_str)
    {
        push_name(&mut names, name);
    }
    names.sort();
    names.dedup();
    names
}

fn push_name(names: &mut Vec<String>, name: &str) {
    let name = name.trim();
    if !name.is_empty() {
        names.push(name.to_owned());
    }
}

fn profiles_path(dir: &Path) -> PathBuf {
    dir.join("horizon-skins.json")
}

fn read_profiles(dir: &Path) -> Result<Map<String, Value>, String> {
    match std::fs::read(profiles_path(dir)) {
        Ok(bytes) => serde_json::from_slice::<Value>(&bytes)
            .ok()
            .and_then(|value| value.as_object().cloned())
            .ok_or_else(|| "horizon-skins.json is not an object".to_owned()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Map::new()),
        Err(error) => Err(error.to_string()),
    }
}

fn write_choice(dir: &Path, id: &str, active: &Active) -> Result<(), String> {
    let mut profiles = read_profiles(dir)?;
    let entry = profiles
        .entry(active.key.clone())
        .or_insert_with(|| Value::Object(Map::new()));
    if !entry.is_object() {
        *entry = Value::Object(Map::new());
    }
    if entry.get("cape").and_then(Value::as_str) == Some("hidden") {
        return Ok(());
    }
    entry
        .as_object_mut()
        .unwrap()
        .insert("cape".to_owned(), json!({ "local": id }));
    write_profiles(dir, &profiles)
}

fn migrate_profiles(dir: &Path, root: &Path) -> Result<(), String> {
    let marker = root.join(PROFILE_MIGRATION);
    if marker.is_file() {
        return Ok(());
    }
    let owned = cached_cape_ids(root);
    let mut profiles = read_profiles(dir)?;
    let keys: Vec<String> = profiles.keys().cloned().collect();
    let mut empty = Vec::new();
    let mut changed = false;
    for key in keys {
        let Some(entry) = profiles.get_mut(&key).and_then(Value::as_object_mut) else {
            continue;
        };
        let local = entry
            .get("cape")
            .and_then(Value::as_object)
            .and_then(|cape| cape.get("local"))
            .and_then(Value::as_str);
        if local.is_some_and(|id| owned.contains(id)) {
            entry.remove("cape");
            changed = true;
            if entry.is_empty() {
                empty.push(key);
            }
        }
    }
    for key in empty {
        profiles.remove(&key);
    }
    if changed {
        write_profiles(dir, &profiles)?;
        eprintln!("[custom_capes] removed stale local capes from other profiles");
    }
    write_atomic(&marker, b"2\n")?;
    Ok(())
}

fn cached_cape_ids(root: &Path) -> HashSet<String> {
    let Ok(entries) = std::fs::read_dir(cache::capes_dir(root)) else {
        return HashSet::new();
    };
    let mut ids = HashSet::new();
    for entry in entries.flatten() {
        if entry.path().extension().and_then(|ext| ext.to_str()) != Some("png") {
            continue;
        }
        if let Ok(bytes) = std::fs::read(entry.path()) {
            ids.insert(sha256::hex(sha256::sha256(&bytes)));
        }
    }
    ids
}

fn write_profiles(dir: &Path, profiles: &Map<String, Value>) -> Result<(), String> {
    let text = serde_json::to_string_pretty(&Value::Object(profiles.clone()))
        .map_err(|error| error.to_string())?;
    write_atomic(&profiles_path(dir), format!("{text}\n").as_bytes())
}

fn write_image(dir: &Path, id: &str, bytes: &[u8]) -> Result<(), String> {
    let path = dir
        .join("game-wardrobe")
        .join("images")
        .join(format!("{id}.png"));
    write_atomic(&path, bytes)
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let temp = path.with_extension("tmp");
    std::fs::write(&temp, bytes).map_err(|error| error.to_string())?;
    match std::fs::rename(&temp, path) {
        Ok(()) => Ok(()),
        Err(error) => {
            let _ = std::fs::remove_file(path);
            std::fs::rename(&temp, path).map_err(|_| error.to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{install, local_hidden, wanted_hash};
    use crate::config::{self, Config};
    use crate::index::Index;
    use crate::{cache, identity, sha256};
    use serde_json::Value;
    use std::path::{Path, PathBuf};

    fn temp_dir(name: &str) -> PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("custom-capes-native-{name}-{stamp}"))
    }

    fn prepare(dir: &Path) {
        config::write_default(dir, &Config::default()).unwrap();
        let root = cache::root(dir);
        let mut index = Index::empty();
        index
            .names
            .insert("poarthy".into(), "fd9a5d9928420208".into());
        cache::write_index(&root, &index, None).unwrap();
        cache::write_cape(&root, "fd9a5d9928420208", b"cape").unwrap();
        std::fs::write(dir.join("horizon-player.txt"), "name:Player98410\n").unwrap();
        std::fs::write(dir.join("android-launcher.json"), r#"{"name":"Poarthy"}"#).unwrap();
    }

    fn choose_offline(dir: &Path, name: &str) {
        let path = dir.join("accounts").join("accounts.json");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            path,
            format!(r#"{{"offline_selected":"{name}","offline":["{name}"]}}"#),
        )
        .unwrap();
    }

    fn choose_ely(dir: &Path, name: &str, uuid: u128) {
        choose_account(dir, "ely", name, uuid);
    }

    fn choose_account(dir: &Path, provider: &str, name: &str, uuid: u128) {
        let path = dir.join("accounts").join("accounts.json");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let prefix = if provider == "ely" { "ely" } else { "" };
        std::fs::write(
            path,
            format!(
                r#"{{"selected":"{prefix}{uuid:032x}","accounts":[{{"provider":"{provider}","uuid":"{uuid:032x}","name":"{name}"}}]}}"#
            ),
        )
        .unwrap();
    }

    fn cape_id() -> String {
        sha256::hex(sha256::sha256(b"cape"))
    }

    #[test]
    fn writes_native_choice_only_for_the_active_profile() {
        let dir = temp_dir("write");
        prepare(&dir);
        choose_offline(&dir, "Poarthy");
        std::fs::write(
            dir.join("horizon-skins.json"),
            r#"{"offline:Player98410":{"skin":"keep"},"offline:Poarthy":{"skin":"keep","cape":"account"}}"#,
        )
        .unwrap();
        let id = install(&dir, None).unwrap().unwrap();
        assert_eq!(id, cape_id());
        let image = dir
            .join("game-wardrobe")
            .join("images")
            .join(format!("{id}.png"));
        assert_eq!(std::fs::read(image).unwrap(), b"cape");
        let profiles: Value =
            serde_json::from_slice(&std::fs::read(dir.join("horizon-skins.json")).unwrap())
                .unwrap();
        assert_eq!(profiles["offline:Poarthy"]["skin"], "keep");
        assert_eq!(profiles["offline:Poarthy"]["cape"]["local"], id);
        assert_eq!(profiles["offline:Player98410"]["skin"], "keep");
        assert!(profiles["offline:Player98410"].get("cape").is_none());
        assert!(profiles.get("").is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn another_players_name_does_not_get_the_cape() {
        let dir = temp_dir("other-name");
        prepare(&dir);
        choose_offline(&dir, "Player98410");
        std::fs::write(
            dir.join("horizon-skins.json"),
            format!(
                r#"{{"offline:Player98410":{{"cape":{{"local":"{id}"}}}}}}"#,
                id = cape_id()
            ),
        )
        .unwrap();
        assert!(wanted_hash(&dir, None).is_none());
        assert!(install(&dir, None).unwrap().is_none());
        let profiles: Value =
            serde_json::from_slice(&std::fs::read(dir.join("horizon-skins.json")).unwrap())
                .unwrap();
        assert!(profiles.get("offline:Player98410").is_none());
        assert!(!dir.join("game-wardrobe").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn elyby_account_uses_only_its_profile_key() {
        let dir = temp_dir("ely");
        prepare(&dir);
        let uuid = 0xf57323e678584c14b72945d19eb59227;
        choose_ely(&dir, "Poarthy", uuid);
        std::fs::write(
            dir.join("horizon-skins.json"),
            format!(
                r#"{{"ely{uuid:032x}":{{"skin":"keep"}},"offline:Player98410":{{"skin":"keep"}}}}"#
            ),
        )
        .unwrap();
        let id = install(&dir, Some(uuid)).unwrap().unwrap();
        let profiles: Value =
            serde_json::from_slice(&std::fs::read(dir.join("horizon-skins.json")).unwrap())
                .unwrap();
        let key = format!("ely{uuid:032x}");
        assert_eq!(profiles[&key]["cape"]["local"], id);
        assert_eq!(profiles[&key]["skin"], "keep");
        assert!(profiles["offline:Player98410"].get("cape").is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn microsoft_account_uses_its_uuid_key() {
        let dir = temp_dir("microsoft");
        prepare(&dir);
        let uuid = 0x069a79f444e94726a5befca90e38aaf5;
        choose_account(&dir, "microsoft", "Poarthy", uuid);
        std::fs::write(
            dir.join("horizon-skins.json"),
            format!(
                r#"{{"{uuid:032x}":{{"skin":"keep"}},"offline:Player98410":{{"skin":"keep"}}}}"#
            ),
        )
        .unwrap();
        let id = install(&dir, Some(uuid)).unwrap().unwrap();
        let profiles: Value =
            serde_json::from_slice(&std::fs::read(dir.join("horizon-skins.json")).unwrap())
                .unwrap();
        assert_eq!(profiles[format!("{uuid:032x}")]["cape"]["local"], id);
        assert_eq!(profiles[format!("{uuid:032x}")]["skin"], "keep");
        assert!(profiles["offline:Player98410"].get("cape").is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn hidden_active_choice_is_left_alone() {
        let dir = temp_dir("hidden-active");
        prepare(&dir);
        choose_offline(&dir, "Poarthy");
        let original =
            r#"{"offline:Poarthy":{"skin":"keep","cape":"hidden"},"":{"cape":"account"}}"#;
        std::fs::write(dir.join("horizon-skins.json"), original).unwrap();
        let uuid = identity::offline_uuid("Poarthy");
        assert!(local_hidden(&dir, Some(uuid)));
        assert!(wanted_hash(&dir, Some(uuid)).is_some());
        assert!(install(&dir, Some(uuid)).unwrap().is_none());
        assert!(!dir.join("game-wardrobe").exists());
        assert_eq!(
            std::fs::read_to_string(dir.join("horizon-skins.json")).unwrap(),
            original
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn hidden_other_profile_is_preserved() {
        let dir = temp_dir("hidden-other");
        prepare(&dir);
        choose_offline(&dir, "Poarthy");
        std::fs::write(
            dir.join("horizon-skins.json"),
            r#"{"offline:Poarthy":{"cape":"account"},"offline:Other":{"cape":"hidden"}}"#,
        )
        .unwrap();
        let id = install(&dir, None).unwrap().unwrap();
        let profiles: Value =
            serde_json::from_slice(&std::fs::read(dir.join("horizon-skins.json")).unwrap())
                .unwrap();
        assert_eq!(profiles["offline:Poarthy"]["cape"]["local"], id);
        assert_eq!(profiles["offline:Other"]["cape"], "hidden");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn hidden_ely_profile_suppresses_native_install() {
        let dir = temp_dir("hidden-ely");
        prepare(&dir);
        let uuid = 0xf57323e678584c14b72945d19eb59227;
        choose_ely(&dir, "Poarthy", uuid);
        std::fs::write(
            dir.join("horizon-skins.json"),
            format!(r#"{{"ely{uuid:032x}":{{"cape":"hidden"}}}}"#),
        )
        .unwrap();
        assert!(local_hidden(&dir, Some(uuid)));
        assert!(install(&dir, Some(uuid)).unwrap().is_none());
        assert!(!dir.join("game-wardrobe").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn disabled_or_official_cape_leaves_files_alone() {
        let dir = temp_dir("disabled");
        prepare(&dir);
        choose_offline(&dir, "Poarthy");
        std::fs::write(
            dir.join("horizon-skins.json"),
            format!(
                r#"{{"offline:Poarthy":{{"cape":{{"local":"{id}"}}}}}}"#,
                id = cape_id()
            ),
        )
        .unwrap();
        let before = std::fs::read(dir.join("horizon-skins.json")).unwrap();
        let mut config = Config::default();
        config.prefer_official_cape = true;
        config::write_default(&dir, &config).unwrap();
        assert!(install(&dir, None).unwrap().is_none());
        assert!(!dir.join("game-wardrobe").exists());
        assert_eq!(
            std::fs::read(dir.join("horizon-skins.json")).unwrap(),
            before
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn missing_cached_cape_is_not_installed() {
        let dir = temp_dir("missing");
        prepare(&dir);
        choose_offline(&dir, "Poarthy");
        std::fs::remove_file(cache::cape_path(&cache::root(&dir), "fd9a5d9928420208")).unwrap();
        assert!(install(&dir, None).unwrap().is_none());
        assert!(!dir.join("game-wardrobe").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn invalid_profiles_are_not_overwritten() {
        let dir = temp_dir("invalid");
        prepare(&dir);
        choose_offline(&dir, "Poarthy");
        std::fs::write(dir.join("horizon-skins.json"), b"{not json").unwrap();
        assert!(install(&dir, None).is_err());
        assert_eq!(
            std::fs::read(dir.join("horizon-skins.json")).unwrap(),
            b"{not json"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn join_hint_without_accounts_uses_the_offline_key() {
        let dir = temp_dir("hint");
        prepare(&dir);
        std::fs::write(
            dir.join("horizon-skins.json"),
            r#"{"offline:Poarthy":{"cape":"account"}}"#,
        )
        .unwrap();
        let uuid = identity::offline_uuid("Poarthy");
        let id = install(&dir, Some(uuid)).unwrap().unwrap();
        let profiles: Value =
            serde_json::from_slice(&std::fs::read(dir.join("horizon-skins.json")).unwrap())
                .unwrap();
        assert_eq!(profiles["offline:Poarthy"]["cape"]["local"], id);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn without_an_identity_nothing_is_written() {
        let dir = temp_dir("no-identity");
        prepare(&dir);
        assert!(install(&dir, None).unwrap().is_none());
        assert!(!dir.join("game-wardrobe").exists());
        assert!(!dir.join("horizon-skins.json").exists());
        let _ = std::fs::remove_dir_all(dir);
    }
}
