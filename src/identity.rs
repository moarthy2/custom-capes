use crate::md5::md5;

pub fn normalize_uuid_key(input: &str) -> Option<String> {
    let mut out = String::with_capacity(32);
    for ch in input.chars() {
        if ch == '-' {
            continue;
        }
        if !ch.is_ascii_hexdigit() {
            return None;
        }
        out.push(ch.to_ascii_lowercase());
    }
    (out.len() == 32).then_some(out)
}

pub fn normalize_name(name: &str) -> Option<String> {
    let lower = name.to_ascii_lowercase();
    if (1..=16).contains(&lower.len())
        && lower
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    {
        Some(lower)
    } else {
        None
    }
}

pub fn is_valid_hash16(hash: &str) -> bool {
    hash.len() == 16 && hash.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn offline_uuid(name: &str) -> u128 {
    let mut bytes = md5(format!("OfflinePlayer:{name}").as_bytes());
    bytes[6] = (bytes[6] & 0x0f) | 0x30;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    u128::from_be_bytes(bytes)
}

#[cfg(test)]
mod tests {
    use super::{is_valid_hash16, normalize_name, normalize_uuid_key, offline_uuid};

    #[test]
    fn uuid_keys_are_normalized() {
        assert_eq!(
            normalize_uuid_key("069A79F4-44E9-4726-A5BE-FCA90E38AAF5").as_deref(),
            Some("069a79f444e94726a5befca90e38aaf5")
        );
        assert_eq!(
            normalize_uuid_key("069a79f444e94726a5befca90e38aaf5").as_deref(),
            Some("069a79f444e94726a5befca90e38aaf5")
        );
        assert!(normalize_uuid_key("nope").is_none());
    }

    #[test]
    fn names_are_lowercase_and_bounded() {
        assert_eq!(normalize_name("Steve").as_deref(), Some("steve"));
        assert_eq!(normalize_name("a_b_1").as_deref(), Some("a_b_1"));
        assert!(normalize_name("").is_none());
        assert!(normalize_name("has space").is_none());
        assert!(normalize_name("this_name_is_too_long").is_none());
    }

    #[test]
    fn hashes_are_sixteen_hex() {
        assert!(is_valid_hash16("0123456789abcdef"));
        assert!(!is_valid_hash16("0123456789abcde"));
        assert!(!is_valid_hash16("0123456789abcdeg"));
    }

    #[test]
    fn offline_uuid_sets_version_three_and_ietf_variant() {
        let uuid = offline_uuid("Steve");
        let bytes = uuid.to_be_bytes();
        assert_eq!(bytes[6] >> 4, 3);
        assert_eq!(bytes[8] & 0xc0, 0x80);
        assert_eq!(offline_uuid("Steve"), uuid);
        assert_ne!(offline_uuid("Steve"), offline_uuid("Alex"));
        assert_eq!(offline_uuid("Notch"), 0xb50ad385829d3141a2167e7d7539ba7f);
    }
}
