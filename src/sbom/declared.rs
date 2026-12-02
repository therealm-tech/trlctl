//! The charts and images an effective `app.yaml` declares in `sbom` (layout
//! specification §8.6).

use std::collections::BTreeMap;

use serde_yaml_ng::{Mapping, Value};

use super::image::Image;
use crate::validate::config::{display, kind};

const SBOM_KEYS: [&str; 2] = ["images", "charts"];
const CHART_KEYS: [&str; 2] = ["url", "version"];

/// What `sbom` declares, the parts §8.6 leaves unread left out.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Declared {
    /// Each image, keyed by the key of its entry, with its reference.
    pub images: BTreeMap<String, Image>,
    /// Each chart, keyed by name.
    pub charts: BTreeMap<String, Chart>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Chart {
    pub url: String,
    pub version: String,
}

impl Declared {
    /// What the effective `app` mapping declares, and why each part of its
    /// `sbom` that is not read is not.
    #[must_use]
    pub fn read(effective: &Mapping) -> (Self, Vec<String>) {
        let mut declared = Self::default();
        let mut unread = Vec::new();
        let sbom = match effective.get("sbom") {
            None | Some(Value::Null) => return (declared, unread),
            Some(Value::Mapping(sbom)) => sbom,
            Some(other) => {
                unread.push(not_a_mapping("sbom", other));
                return (declared, unread);
            }
        };
        for key in sbom.keys().filter(|key| !is_one_of(key, &SBOM_KEYS)) {
            unread.push(format!(
                "`sbom.{}` is not read: `sbom` holds `images` and `charts`",
                display(key)
            ));
        }
        if let Some(images) = mapping(sbom, "sbom.images", "images", &mut unread) {
            for (key, value) in images {
                match image(key, value) {
                    Ok((name, image)) => {
                        declared.images.insert(name, image);
                    }
                    Err(reason) => unread.push(format!(
                        "`sbom.images.{}` is not read: {reason}",
                        display(key)
                    )),
                }
            }
        }
        if let Some(charts) = mapping(sbom, "sbom.charts", "charts", &mut unread) {
            for (key, value) in charts {
                let field = format!("sbom.charts.{}", display(key));
                match chart(key, value, &field, &mut unread) {
                    Ok((name, chart)) => {
                        declared.charts.insert(name, chart);
                    }
                    Err(reason) => unread.push(format!("`{field}` is not read: {reason}")),
                }
            }
        }
        (declared, unread)
    }
}

fn is_one_of(key: &Value, names: &[&str]) -> bool {
    key.as_str().is_some_and(|key| names.contains(&key))
}

fn not_a_mapping(field: &str, value: &Value) -> String {
    format!(
        "`{field}` is not read: it must be a mapping, found {}",
        kind(value)
    )
}

fn mapping<'a>(
    parent: &'a Mapping,
    field: &str,
    key: &str,
    unread: &mut Vec<String>,
) -> Option<&'a Mapping> {
    match parent.get(key) {
        None | Some(Value::Null) => None,
        Some(Value::Mapping(mapping)) => Some(mapping),
        Some(other) => {
            unread.push(not_a_mapping(field, other));
            None
        }
    }
}

fn image(key: &Value, value: &Value) -> Result<(String, Image), String> {
    let Some(name) = key.as_str().filter(|name| !name.is_empty()) else {
        return Err("its key must be an image name".to_owned());
    };
    if name.contains('@')
        || name
            .rsplit_once(':')
            .is_some_and(|(_, tag)| !tag.contains('/'))
    {
        return Err("its key is an image name, without tag or digest".to_owned());
    }
    let version = non_empty_string(value)?;
    let reference = if version.contains('@') || !version.contains(':') {
        format!("{name}:{version}")
    } else {
        format!("{name}@{version}")
    };
    let image =
        Image::parse(&reference).ok_or_else(|| "its key must be an image name".to_owned())?;
    Ok((name.to_owned(), image))
}

fn chart(
    key: &Value,
    value: &Value,
    field: &str,
    unread: &mut Vec<String>,
) -> Result<(String, Chart), String> {
    let Some(name) = key.as_str().filter(|name| !name.is_empty()) else {
        return Err("its key must be a chart name".to_owned());
    };
    let Value::Mapping(entry) = value else {
        return Err(format!("it must be a mapping, found {}", kind(value)));
    };
    for key in entry.keys().filter(|key| !is_one_of(key, &CHART_KEYS)) {
        unread.push(format!(
            "`{field}.{}` is not read: a chart holds `url` and `version`",
            display(key)
        ));
    }
    let field_value = |name: &str| match entry.get(name) {
        None | Some(Value::Null) => Err(format!("`{name}` must be set")),
        Some(value) => non_empty_string(value)
            .map_err(|reason| format!("`{name}` {}", reason.trim_start_matches("it "))),
    };
    Ok((
        name.to_owned(),
        Chart {
            url: field_value("url")?.to_owned(),
            version: field_value("version")?.to_owned(),
        },
    ))
}

fn non_empty_string(value: &Value) -> Result<&str, String> {
    match value {
        Value::String(text) if !text.is_empty() => Ok(text),
        Value::String(_) => Err("it must not be empty".to_owned()),
        Value::Number(number) => Err(format!(
            "it must be a string, found the number {number}: quote it"
        )),
        other => Err(format!("it must be a string, found {}", kind(other))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(yaml: &str) -> (Declared, Vec<String>) {
        Declared::read(&serde_yaml_ng::from_str(yaml).unwrap())
    }

    #[test]
    fn reads_images_by_tag_digest_or_both() {
        let digest = "sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let (declared, unread) = read(&format!(
            "sbom:\n  images:\n    nginx: \"1.27\"\n    ghcr.io/org/a: {digest}\n    ghcr.io/org/b: v1@{digest}\n"
        ));
        assert!(unread.is_empty(), "{unread:?}");
        let nginx = &declared.images["nginx"];
        assert_eq!(
            (nginx.name(), nginx.tag.as_deref()),
            ("docker.io/library/nginx".to_owned(), Some("1.27"))
        );
        let a = &declared.images["ghcr.io/org/a"];
        assert_eq!(
            (a.tag.as_deref(), a.digest.as_deref()),
            (None, Some(digest))
        );
        let b = &declared.images["ghcr.io/org/b"];
        assert_eq!(
            (b.tag.as_deref(), b.digest.as_deref()),
            (Some("v1"), Some(digest))
        );
    }

    #[test]
    fn reads_charts() {
        let (declared, unread) = read(
            "sbom:\n  charts:\n    cilium:\n      url: https://helm.cilium.io\n      version: \"1.16.1\"\n",
        );
        assert!(unread.is_empty(), "{unread:?}");
        assert_eq!(
            declared.charts["cilium"],
            Chart {
                url: "https://helm.cilium.io".to_owned(),
                version: "1.16.1".to_owned(),
            }
        );
    }

    #[test]
    fn declares_nothing_without_sbom() {
        assert_eq!(read("namespace: web\n"), (Declared::default(), Vec::new()));
    }

    #[test]
    fn leaves_unread_what_does_not_follow_its_form() {
        let (declared, unread) = read(
            "sbom:\n  images:\n    good: v1\n    number: 1.10\n    empty: \"\"\n    tagged:v1: v1\n  charts:\n    nover:\n      url: https://charts.example.com\n      extra: x\n    list: []\n  other: {}\n",
        );
        assert_eq!(declared.images.keys().collect::<Vec<_>>(), ["good"]);
        assert!(declared.charts.is_empty());
        assert_eq!(
            unread,
            [
                "`sbom.other` is not read: `sbom` holds `images` and `charts`",
                "`sbom.images.number` is not read: it must be a string, found the number 1.1: quote it",
                "`sbom.images.empty` is not read: it must not be empty",
                "`sbom.images.tagged:v1` is not read: its key is an image name, without tag or digest",
                "`sbom.charts.nover.extra` is not read: a chart holds `url` and `version`",
                "`sbom.charts.nover` is not read: `version` must be set",
                "`sbom.charts.list` is not read: it must be a mapping, found a sequence",
            ]
        );
    }

    #[test]
    fn leaves_unread_an_sbom_that_is_no_mapping() {
        let (declared, unread) = read("sbom: [nginx]\n");
        assert_eq!(declared, Declared::default());
        assert_eq!(
            unread,
            ["`sbom` is not read: it must be a mapping, found a sequence"]
        );
    }
}
