/// Whether `name` is a lowercase DNS label as the layout specification §5 requires for
/// `<app>`, `<env>`, `<cluster>` and `<instance>`.
#[must_use]
pub fn is_valid_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    let (Some(first), Some(last)) = (bytes.first(), bytes.last()) else {
        return false;
    };
    bytes.len() <= 63
        && first.is_ascii_alphanumeric()
        && last.is_ascii_alphanumeric()
        && bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
}

/// Helm's limit on a release name, which the layout specification §8.4 also
/// places on a name built from an instance's names.
pub const MAX_RELEASE_NAME: usize = 53;

/// `name` shortened as the layout specification §8.4 describes when it is
/// longer than [`MAX_RELEASE_NAME`]: its first 44 characters without a
/// trailing `-`, then `-` and the first 8 hexadecimal digits of its SHA-256.
#[must_use]
pub fn shortened(name: &str) -> String {
    if name.chars().count() <= MAX_RELEASE_NAME {
        return name.to_owned();
    }
    let head: String = name.chars().take(44).collect();
    format!("{}-{}", head.trim_end_matches('-'), &sha256_hex(name)[..8])
}

/// The lowercase hexadecimal SHA-256 digest of `text`, encoded in UTF-8.
#[must_use]
pub fn sha256_hex(text: &str) -> String {
    use sha2::{Digest, Sha256};
    use std::fmt::Write as _;
    Sha256::digest(text.as_bytes())
        .iter()
        .fold(String::with_capacity(64), |mut hex, byte| {
            let _ = write!(hex, "{byte:02x}");
            hex
        })
}

#[cfg(test)]
mod tests {
    use super::{is_valid_name, shortened};

    #[test]
    fn shortens_the_example_of_the_specification() {
        assert_eq!(
            shortened("prod-eu-west-1-production-kube-prometheus-stack-default"),
            "prod-eu-west-1-production-kube-prometheus-st-c3a6b83a"
        );
    }

    #[test]
    fn keeps_a_name_within_the_limit() {
        let name = "a".repeat(53);
        assert_eq!(shortened(&name), name);
    }

    #[test]
    fn drops_a_trailing_dash_before_the_digest() {
        let name = format!("{}-{}", "a".repeat(43), "b".repeat(20));
        let short = shortened(&name);
        assert!(
            short.starts_with(&format!("{}-", "a".repeat(43))),
            "{short}"
        );
        assert_eq!(short.len(), 52);
    }

    #[test]
    fn accepts_lowercase_labels() {
        for name in ["a", "prod-eu-1", "0x", "a-b-c", &"a".repeat(63)] {
            assert!(is_valid_name(name), "{name}");
        }
    }

    #[test]
    fn rejects_everything_else() {
        for name in [
            "",
            "-a",
            "a-",
            "Prod",
            "prod_eu",
            "prod.eu",
            "café",
            &"a".repeat(64),
        ] {
            assert!(!is_valid_name(name), "{name}");
        }
    }
}
