use std::collections::HashMap;
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::config::NameFallback;
use crate::identity;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Index {
    pub version: u32,
    pub generated: String,
    pub uuids: HashMap<String, String>,
    pub names: HashMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IndexError(pub String);

impl fmt::Display for IndexError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Index {
    #[cfg(test)]
    pub fn empty() -> Self {
        Self {
            version: 1,
            generated: String::new(),
            uuids: HashMap::new(),
            names: HashMap::new(),
        }
    }

    pub fn from_json(bytes: &[u8]) -> Result<Self, IndexError> {
        let raw: Self = serde_json::from_slice(bytes)
            .map_err(|error| IndexError(format!("invalid index JSON: {error}")))?;
        if raw.version != 1 {
            return Err(IndexError(format!(
                "unsupported index version {}",
                raw.version
            )));
        }

        let mut index = Self {
            version: 1,
            generated: raw.generated,
            uuids: HashMap::with_capacity(raw.uuids.len()),
            names: HashMap::with_capacity(raw.names.len()),
        };

        for (key, value) in raw.uuids {
            let Some(key) = identity::normalize_uuid_key(&key) else {
                continue;
            };
            if !identity::is_valid_hash16(&value) {
                continue;
            }
            index.uuids.insert(key, value.to_ascii_lowercase());
        }

        for (key, value) in raw.names {
            let Some(key) = identity::normalize_name(&key) else {
                continue;
            };
            if !identity::is_valid_hash16(&value) {
                continue;
            }
            index.names.insert(key, value.to_ascii_lowercase());
        }

        Ok(index)
    }

    pub fn to_json(&self) -> Vec<u8> {
        serde_json::to_vec_pretty(self).unwrap_or_default()
    }

    pub fn resolve(&self, uuid: u128, name: &str, fallback: NameFallback) -> Option<&str> {
        let uuid_key = format!("{uuid:032x}");
        if let Some(hash) = self.uuids.get(&uuid_key) {
            return Some(hash);
        }

        let name_key = identity::normalize_name(name)?;
        if fallback == NameFallback::OfflineOnly && uuid != identity::offline_uuid(name) {
            return None;
        }

        self.names.get(&name_key).map(String::as_str)
    }
}

#[cfg(test)]
mod tests {
    use super::Index;
    use crate::config::NameFallback;
    use crate::identity::offline_uuid;

    fn index(json: &str) -> Index {
        Index::from_json(json.as_bytes()).unwrap()
    }

    #[test]
    fn rejects_unknown_versions() {
        assert!(Index::from_json(br#"{"version":2}"#).is_err());
        assert!(Index::from_json(br#"{}"#).is_err());
        assert!(Index::from_json(br#"{"version":1}"#).is_ok());
    }

    #[test]
    fn skips_invalid_entries() {
        let index = index(
            r#"{
                "version": 1,
                "uuids": {
                    "069A79F4-44E9-4726-A5BE-FCA90E38AAF5": "0123456789ABCDEF",
                    "bad": "0123456789abcdef",
                    "11111111111111111111111111111111": "nope"
                },
                "names": {
                    "Steve": "fedcba9876543210",
                    "bad name": "0123456789abcdef"
                }
            }"#,
        );
        assert_eq!(
            index
                .uuids
                .get("069a79f444e94726a5befca90e38aaf5")
                .map(String::as_str),
            Some("0123456789abcdef")
        );
        assert_eq!(index.uuids.len(), 1);
        assert_eq!(index.names.len(), 1);
        assert!(index.names.contains_key("steve"));
    }

    #[test]
    fn uuid_entries_win_over_names() {
        let index = index(
            r#"{
                "version": 1,
                "uuids": {"069a79f444e94726a5befca90e38aaf5": "0123456789abcdef"},
                "names": {"steve": "fedcba9876543210"}
            }"#,
        );
        assert_eq!(
            index.resolve(
                0x069a79f444e94726a5befca90e38aaf5,
                "steve",
                NameFallback::Always
            ),
            Some("0123456789abcdef")
        );
    }

    #[test]
    fn names_match_case_insensitively() {
        let index = index(
            r#"{
                "version": 1,
                "names": {"steve": "fedcba9876543210"}
            }"#,
        );
        assert_eq!(
            index.resolve(1, "Steve", NameFallback::Always),
            Some("fedcba9876543210")
        );
    }

    #[test]
    fn offline_only_rejects_premium_names_but_allows_offline_names() {
        let index = index(
            r#"{
                "version": 1,
                "names": {"steve": "fedcba9876543210"}
            }"#,
        );
        assert_eq!(
            index.resolve(
                0x069a79f444e94726a5befca90e38aaf5,
                "steve",
                NameFallback::OfflineOnly
            ),
            None
        );
        assert_eq!(
            index.resolve(offline_uuid("steve"), "steve", NameFallback::OfflineOnly),
            Some("fedcba9876543210")
        );
        assert_eq!(
            index.resolve(offline_uuid("Steve"), "Steve", NameFallback::OfflineOnly),
            Some("fedcba9876543210")
        );
    }

    #[test]
    fn misses_are_none() {
        let index = index(r#"{"version":1}"#);
        assert_eq!(index.resolve(1, "steve", NameFallback::Always), None);
    }
}
