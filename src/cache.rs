use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::MOD_ID;
use crate::index::Index;

pub fn root(instance_dir: &Path) -> PathBuf {
    instance_dir.join(MOD_ID).join("cache")
}

pub fn index_path(root: &Path) -> PathBuf {
    root.join("index.json")
}

pub fn etag_path(root: &Path) -> PathBuf {
    root.join("index.etag")
}

pub fn capes_dir(root: &Path) -> PathBuf {
    root.join("capes")
}

pub fn cape_path(root: &Path, hash: &str) -> PathBuf {
    capes_dir(root).join(format!("{hash}.png"))
}

pub fn read_index(root: &Path) -> Option<Index> {
    let bytes = std::fs::read(index_path(root)).ok()?;
    match Index::from_json(&bytes) {
        Ok(index) => Some(index),
        Err(error) => {
            eprintln!("[custom_capes] ignoring cached index: {error}");
            None
        }
    }
}

pub fn write_index(root: &Path, index: &Index, etag: Option<&str>) -> std::io::Result<()> {
    std::fs::create_dir_all(root)?;
    write_atomic(&index_path(root), &index.to_json())?;
    match etag {
        Some(etag) => write_atomic(&etag_path(root), etag.as_bytes())?,
        None => {
            let _ = std::fs::remove_file(etag_path(root));
        }
    }
    Ok(())
}

pub fn read_etag(root: &Path) -> Option<String> {
    let etag = std::fs::read_to_string(etag_path(root)).ok()?;
    let etag = etag.trim();
    (!etag.is_empty()).then(|| etag.to_owned())
}

pub fn read_cape(root: &Path, hash: &str) -> Option<Vec<u8>> {
    let path = cape_path(root, hash);
    let metadata = std::fs::metadata(&path).ok()?;
    if metadata.len() > crate::png::MAX_DOWNLOAD as u64 {
        let _ = std::fs::remove_file(path);
        return None;
    }
    std::fs::read(path).ok()
}

pub fn write_cape(root: &Path, hash: &str, bytes: &[u8]) -> std::io::Result<()> {
    std::fs::create_dir_all(capes_dir(root))?;
    write_atomic(&cape_path(root, hash), bytes)
}

pub fn remove_cape(root: &Path, hash: &str) {
    let _ = std::fs::remove_file(cape_path(root, hash));
}

pub fn cleanup(root: &Path, max_age: Duration) -> usize {
    let Ok(entries) = std::fs::read_dir(capes_dir(root)) else {
        return 0;
    };
    let now = SystemTime::now();
    let mut removed = 0;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("png") {
            continue;
        }
        let old = entry
            .metadata()
            .ok()
            .and_then(|metadata| metadata.modified().ok())
            .and_then(|modified| now.duration_since(modified).ok())
            .is_some_and(|age| age > max_age);
        if old && std::fs::remove_file(path).is_ok() {
            removed += 1;
        }
    }
    removed
}

fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let temp = path.with_extension("tmp");
    std::fs::write(&temp, bytes)?;
    match std::fs::rename(&temp, path) {
        Ok(()) => Ok(()),
        Err(error) => {
            let _ = std::fs::remove_file(path);
            std::fs::rename(&temp, path).map_err(|_| error)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{cleanup, read_cape, read_index, root, write_cape, write_index};
    use crate::index::Index;
    use std::time::Duration;

    fn temp_root(name: &str) -> std::path::PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("custom-capes-{name}-{stamp}"))
    }

    #[test]
    fn index_and_cape_round_trip() {
        let dir = temp_root("cache");
        let root = root(&dir);
        let mut index = Index::empty();
        index
            .names
            .insert("steve".into(), "0123456789abcdef".into());
        write_index(&root, &index, Some("\"etag\"")).unwrap();
        assert_eq!(read_index(&root), Some(index));
        assert_eq!(read_index(&root).unwrap().names.len(), 1);
        write_cape(&root, "0123456789abcdef", &[1, 2, 3]).unwrap();
        assert_eq!(read_cape(&root, "0123456789abcdef"), Some(vec![1, 2, 3]));
        std::thread::sleep(Duration::from_millis(5));
        assert_eq!(cleanup(&root, Duration::ZERO), 1);
        let _ = std::fs::remove_dir_all(dir);
    }
}
