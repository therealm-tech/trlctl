use std::fmt::Write as _;

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use serde_json::Value;

use crate::names::sha256_hex;

/// The longest file name, in bytes, of the common file systems.
const MAX_FILE_NAME: usize = 255;

/// One Kubernetes object an instance deploys, as its source renders it.
#[derive(Debug, Clone, PartialEq)]
pub struct Object {
    pub api_version: String,
    pub kind: String,
    /// The namespace the object carries; `None` for a cluster-scoped object
    /// and for a namespaced one that takes the instance's.
    pub namespace: Option<String>,
    pub name: String,
    pub manifest: Value,
}

impl Object {
    /// The API group, empty for the core group.
    #[must_use]
    pub fn group(&self) -> &str {
        self.api_version
            .rsplit_once('/')
            .map_or("", |(group, _)| group)
    }

    /// `<kind>[.<group>]_[<namespace>_]<name>.yaml`, each part escaped, so two
    /// objects share a file name only when they are the same object. Past
    /// the 255 bytes a file name may hold, it keeps its first 241 and gets
    /// `-` and 8 hexadecimal digits of its SHA-256.
    #[must_use]
    pub fn file_name(&self) -> String {
        let mut kind = escape(&self.kind);
        if !self.group().is_empty() {
            kind = format!("{kind}.{}", escape(self.group()));
        }
        let stem = match &self.namespace {
            Some(namespace) => format!("{kind}_{}_{}", escape(namespace), escape(&self.name)),
            None => format!("{kind}_{}", escape(&self.name)),
        };
        if stem.len() + ".yaml".len() <= MAX_FILE_NAME {
            return format!("{stem}.yaml");
        }
        // `escape` leaves only ASCII, so any byte index is a char boundary.
        format!("{}-{}.yaml", &stem[..241], &sha256_hex(&stem)[..8])
    }

    /// The manifest as YAML, with the keys of every mapping sorted.
    ///
    /// # Errors
    ///
    /// When the manifest cannot be written as YAML.
    pub fn to_yaml(&self) -> Result<String> {
        Ok(serde_yaml_ng::to_string(&self.manifest)?)
    }
}

/// `text` with every character a file name may not portably hold, and `_`
/// which separates the parts of one, written `%XX`.
pub(crate) fn escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_ascii_alphanumeric() || c == '-' || c == '.' {
            escaped.push(c);
        } else {
            let mut buffer = [0; 4];
            for byte in c.encode_utf8(&mut buffer).bytes() {
                let _ = write!(escaped, "%{byte:02X}");
            }
        }
    }
    escaped
}

/// The objects of a stream of YAML documents; `origin` names it in errors.
pub(crate) fn from_yaml(text: &str, origin: &str) -> Result<Vec<Object>> {
    let mut objects = Vec::new();
    for document in serde_yaml_ng::Deserializer::from_str(text) {
        let value = Value::deserialize(document)
            .with_context(|| format!("{origin}: not a YAML manifest"))?;
        add(value, origin, &mut objects)?;
    }
    Ok(objects)
}

/// The objects of the JSON a Jsonnet file evaluates to: one manifest or an
/// array of manifests (layout specification §8.3).
pub(crate) fn from_json(text: &str, origin: &str) -> Result<Vec<Object>> {
    let value: Value =
        serde_json::from_str(text).with_context(|| format!("{origin}: not a JSON manifest"))?;
    let mut objects = Vec::new();
    match value {
        Value::Array(items) => {
            for item in items {
                add(item, origin, &mut objects)?;
            }
        }
        value => add(value, origin, &mut objects)?,
    }
    Ok(objects)
}

/// Adds the object `value` holds to `objects`, or the items of a list; an
/// empty document adds nothing.
fn add(value: Value, origin: &str, objects: &mut Vec<Object>) -> Result<()> {
    let Value::Object(map) = value else {
        if value.is_null() {
            return Ok(());
        }
        bail!("{origin}: a manifest that is not a mapping");
    };
    let text = |path: &[&str]| {
        let mut value = map.get(path[0])?;
        for key in &path[1..] {
            value = value.get(key)?;
        }
        value.as_str().map(ToOwned::to_owned)
    };
    let kind = text(&["kind"]).with_context(|| format!("{origin}: a manifest without `kind`"))?;
    // `v1` alone: a custom resource whose kind ends in `List` is an object.
    if kind.ends_with("List")
        && map.get("apiVersion").and_then(Value::as_str) == Some("v1")
        && let Some(Value::Array(items)) = map.get("items")
    {
        for item in items.clone() {
            add(item, origin, objects)?;
        }
        return Ok(());
    }
    let api_version = text(&["apiVersion"])
        .with_context(|| format!("{origin}: a {kind} without `apiVersion`"))?;
    let name = text(&["metadata", "name"])
        .with_context(|| format!("{origin}: a {kind} without `metadata.name`"))?;
    objects.push(Object {
        api_version,
        kind,
        namespace: text(&["metadata", "namespace"]).filter(|n| !n.is_empty()),
        name,
        manifest: Value::Object(map),
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{from_json, from_yaml};

    #[test]
    fn reads_every_document_of_a_stream_and_skips_empty_ones() {
        let text = "---\n# a comment only\n---\napiVersion: v1\nkind: ConfigMap\nmetadata:\n  name: a\n---\napiVersion: apps/v1\nkind: Deployment\nmetadata:\n  name: b\n  namespace: web\n";
        let objects = from_yaml(text, "x").unwrap();
        let names: Vec<String> = objects.iter().map(super::Object::file_name).collect();
        assert_eq!(names, ["ConfigMap_a.yaml", "Deployment.apps_web_b.yaml"]);
    }

    #[test]
    fn expands_lists() {
        let text = r#"{"apiVersion": "v1", "kind": "List", "items": [
            {"apiVersion": "v1", "kind": "Secret", "metadata": {"name": "a"}},
            {"apiVersion": "v1", "kind": "Secret", "metadata": {"name": "b"}}
        ]}"#;
        assert_eq!(from_json(text, "x").unwrap().len(), 2);
    }

    #[test]
    fn reads_an_array_of_manifests() {
        let text = json!([
            {"apiVersion": "v1", "kind": "Namespace", "metadata": {"name": "a"}},
            {"apiVersion": "rbac.authorization.k8s.io/v1", "kind": "ClusterRole", "metadata": {"name": "system:x_y"}}
        ])
        .to_string();
        let objects = from_json(&text, "x").unwrap();
        assert_eq!(objects[0].group(), "");
        assert_eq!(
            objects[1].file_name(),
            "ClusterRole.rbac.authorization.k8s.io_system%3Ax%5Fy.yaml"
        );
    }

    #[test]
    fn keeps_a_custom_resource_whose_kind_ends_in_list() {
        let text = r#"{"apiVersion": "example.com/v1", "kind": "AccessList", "metadata": {"name": "a"}, "items": [{"user": "b"}]}"#;
        let objects = from_json(text, "x").unwrap();
        assert_eq!(objects[0].file_name(), "AccessList.example.com_a.yaml");
    }

    #[test]
    fn shortens_a_file_name_past_255_bytes() {
        let name = "n".repeat(253);
        let text = format!(
            r#"{{"apiVersion": "v1", "kind": "ConfigMap", "metadata": {{"name": "{name}", "namespace": "web"}}}}"#
        );
        let file = from_json(&text, "x").unwrap()[0].file_name();
        assert_eq!(file.len(), 255);
        assert!(file.starts_with("ConfigMap_web_nnn"), "{file}");
    }

    #[test]
    fn names_the_origin_of_a_manifest_without_a_name() {
        let error = from_yaml(
            "apiVersion: v1\nkind: ConfigMap\n",
            "apps/a/manifests/c.yaml",
        )
        .unwrap_err()
        .to_string();
        assert_eq!(
            error,
            "apps/a/manifests/c.yaml: a ConfigMap without `metadata.name`"
        );
    }

    #[test]
    fn writes_the_keys_sorted() {
        let objects = from_yaml(
            "metadata:\n  name: a\nkind: ConfigMap\napiVersion: v1\ndata:\n  z: '1'\n  a: '2'\n",
            "x",
        )
        .unwrap();
        assert_eq!(
            objects[0].to_yaml().unwrap(),
            "apiVersion: v1\ndata:\n  a: '2'\n  z: '1'\nkind: ConfigMap\nmetadata:\n  name: a\n"
        );
    }
}
