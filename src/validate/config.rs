use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::Path;

use anyhow::{Context, Result};
use serde_yaml_ng::{Mapping, Value};
use tracing::debug;

use super::{Findings, argocd, unreadable};
use crate::urls::{is_git_url, without_credentials};

/// The `app.yaml` fields whose type is a string (layout specification §8.1).
pub(super) const STRING_FIELDS: [&str; 5] = ["url", "chart", "path", "revision", "namespace"];

pub(crate) enum Loaded {
    Missing,
    Unparsable(String),
    Value(Value),
}

pub(crate) fn load(path: &Path) -> Result<Loaded> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            debug!(path = %path.display(), "YAML file missing");
            return Ok(Loaded::Missing);
        }
        Err(error) => return Err(error).with_context(|| unreadable(path)),
    };
    if text.trim().is_empty() {
        debug!(path = %path.display(), "YAML file empty");
        return Ok(Loaded::Value(Value::Null));
    }
    Ok(match serde_yaml_ng::from_str(&text) {
        Ok(value) => {
            debug!(path = %path.display(), "YAML file loaded");
            Loaded::Value(value)
        }
        Err(error) => {
            debug!(path = %path.display(), %error, "YAML file unparsable");
            Loaded::Unparsable(error.to_string())
        }
    })
}

/// What the file of one level brings to an effective configuration.
pub(crate) enum ConfigLevel {
    /// A null root key, which discards the less specific levels.
    Discard,
    /// Empty when the level contributes nothing.
    Override(Mapping),
}

impl ConfigLevel {
    pub(crate) fn nothing() -> Self {
        Self::Override(Mapping::new())
    }
}

/// A kind of file read at every level of an instance.
pub(super) struct Document {
    pub file_name: &'static str,
    pub root_key: &'static str,
    /// The section requiring the root key to be the only one.
    pub root_section: &'static str,
    /// The section requiring the root key to hold a mapping.
    pub mapping_section: &'static str,
    pub check_fields: fn(&Mapping, &str, &mut Findings),
}

pub(super) const APP: Document = Document {
    file_name: "app.yaml",
    root_key: "app",
    root_section: "§8.1",
    mapping_section: "§8.1",
    check_fields: check_app_fields,
};

/// The level a document describes, after reporting what breaks its shape.
pub(super) fn config_level(
    value: &Value,
    document: &Document,
    file: &str,
    out: &mut Findings,
) -> ConfigLevel {
    let key = document.root_key;
    let root = match value {
        Value::Null => return ConfigLevel::nothing(),
        Value::Mapping(root) => root,
        _ => {
            out.push(
                file,
                document.root_section,
                format!("the document must be a mapping whose only root key is `{key}`"),
            );
            return ConfigLevel::nothing();
        }
    };
    check_only_root_key(root, key, document.root_section, file, out);
    match root.get(key) {
        None => ConfigLevel::nothing(),
        Some(Value::Null) => ConfigLevel::Discard,
        Some(Value::Mapping(fields)) => {
            (document.check_fields)(fields, file, out);
            ConfigLevel::Override(fields.clone())
        }
        Some(other) => {
            out.push(
                file,
                document.mapping_section,
                format!("`{key}` must be a mapping, found {}", kind(other)),
            );
            ConfigLevel::nothing()
        }
    }
}

fn check_only_root_key(
    root: &Mapping,
    allowed: &str,
    section: &str,
    file: &str,
    out: &mut Findings,
) {
    for key in root.keys().filter(|key| key.as_str() != Some(allowed)) {
        out.push(
            file,
            section,
            format!(
                "root key `{}` is not allowed: `{allowed}` is the only root key",
                display(key)
            ),
        );
    }
}

pub(super) fn check_strings(
    fields: &Mapping,
    names: &[&str],
    section: &str,
    file: &str,
    out: &mut Findings,
) {
    for name in names {
        match fields.get(*name) {
            None | Some(Value::Null | Value::String(_)) => {}
            Some(other) => out.push(
                file,
                section,
                format!("`{name}` must be a string, found {}", kind(other)),
            ),
        }
    }
}

pub(super) fn check_mapping(
    fields: &Mapping,
    name: &str,
    section: &str,
    file: &str,
    out: &mut Findings,
) {
    match fields.get(name) {
        None | Some(Value::Null | Value::Mapping(_)) => {}
        Some(other) => out.push(
            file,
            section,
            format!("`{name}` must be a mapping, found {}", kind(other)),
        ),
    }
}

pub(super) fn check_non_empty_strings(
    effective: &Mapping,
    names: &[&str],
    configuration: &str,
    section: &str,
    file: &str,
    out: &mut Findings,
) {
    for name in names {
        if let Some(Value::String(value)) = effective.get(*name)
            && value.is_empty()
        {
            out.push(
                file,
                section,
                format!("{configuration}: `{name}` must not be empty"),
            );
        }
    }
}

fn check_app_fields(app: &Mapping, file: &str, out: &mut Findings) {
    check_strings(app, &STRING_FIELDS, "§8.1", file, out);
    check_mapping(app, "dependencies", "§8.1", file, out);
    if let Some(Value::Mapping(entries)) = app.get("dependencies") {
        check_dependency_types(entries, file, out);
    }
    // §8.1 leaves unknown keys unread, so these are no error; their settings
    // would silently not apply.
    for field in argocd::FIELDS {
        if app.contains_key(field) {
            out.warn(
                file,
                Some("§8.1"),
                format!(
                    "`{field}` is not read from `app.yaml`: the Argo CD binding reads it from \
                     `argocd.yaml` (§12.3)"
                ),
            );
        }
    }
}

fn check_dependency_types(entries: &Mapping, file: &str, out: &mut Findings) {
    for (key, value) in entries {
        let Some(name) = key.as_str() else {
            out.push(
                file,
                "§8.5",
                format!("`dependencies` keys are app names, found {}", kind(key)),
            );
            continue;
        };
        match value {
            Value::Null => {}
            Value::Mapping(entry) => match entry.get("instance") {
                None | Some(Value::Null | Value::String(_)) => {}
                Some(other) => out.push(
                    file,
                    "§8.5",
                    format!(
                        "`dependencies.{name}.instance` must be a string, found {}",
                        kind(other)
                    ),
                ),
            },
            other => out.push(
                file,
                "§8.5",
                format!(
                    "`dependencies.{name}` must be a mapping, found {}; \
                     write `{name}: {{}}` to depend on every instance of `{name}`",
                    kind(other)
                ),
            ),
        }
    }
}

/// The effective configuration of `levels`, from least to most specific
/// (layout specification §10.2).
pub(crate) fn effective<'a>(levels: impl IntoIterator<Item = &'a ConfigLevel>) -> Mapping {
    resolve(levels.into_iter().map(|level| ("", level))).0
}

/// The file each value of an effective configuration comes from, keyed by
/// the JSON Pointer (RFC 6901) of each leaf: a scalar, a sequence or an
/// empty mapping.
pub(crate) type Provenance = BTreeMap<String, String>;

/// The effective configuration of `levels`, each given with its file, from
/// least to most specific, and the provenance of its values.
pub(crate) fn resolve<'a>(
    levels: impl IntoIterator<Item = (&'a str, &'a ConfigLevel)>,
) -> (Mapping, Provenance) {
    let mut effective = Mapping::new();
    let mut provenance = Provenance::new();
    for (file, level) in levels {
        match level {
            ConfigLevel::Discard => {
                effective.clear();
                provenance.clear();
            }
            ConfigLevel::Override(fields) => {
                merge(&mut effective, fields, "", file, &mut provenance);
            }
        }
    }
    (effective, provenance)
}

/// Overrides `base` with `over`: mappings combine key by key, a null value
/// removes the key, and anything else replaces.
fn merge(base: &mut Mapping, over: &Mapping, prefix: &str, file: &str, origin: &mut Provenance) {
    for (key, value) in over {
        let pointer = format!("{prefix}/{}", pointer_token(key));
        if value.is_null() {
            base.remove(key);
            forget(origin, &pointer);
            continue;
        }
        if let (Some(Value::Mapping(below)), Value::Mapping(above)) = (base.get_mut(key), value) {
            merge(below, above, &pointer, file, origin);
        } else {
            let value = without_nulls(value);
            forget(origin, &pointer);
            record(&value, &pointer, file, origin);
            base.insert(key.clone(), value);
        }
    }
}

fn pointer_token(key: &Value) -> String {
    display(key).replace('~', "~0").replace('/', "~1")
}

fn forget(origin: &mut Provenance, pointer: &str) {
    let below = format!("{pointer}/");
    origin.retain(|key, _| key != pointer && !key.starts_with(&below));
}

fn record(value: &Value, pointer: &str, file: &str, origin: &mut Provenance) {
    match value {
        Value::Mapping(mapping) if !mapping.is_empty() => {
            for (key, value) in mapping {
                record(
                    value,
                    &format!("{pointer}/{}", pointer_token(key)),
                    file,
                    origin,
                );
            }
        }
        _ => {
            origin.insert(pointer.to_owned(), file.to_owned());
        }
    }
}

fn without_nulls(value: &Value) -> Value {
    match value {
        Value::Mapping(mapping) => Value::Mapping(
            mapping
                .iter()
                .filter(|(_, v)| !v.is_null())
                .map(|(k, v)| (k.clone(), without_nulls(v)))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// Whether `field` is set in `app`: present with a non-null value (layout specification §3).
pub(super) fn is_set(app: &Mapping, field: &str) -> bool {
    app.get(field).is_some_and(|value| !value.is_null())
}

pub(super) struct ClusterRepos {
    pub platform_url: String,
    pub platform_path: String,
}

/// The repositories a `cluster.yaml` names, after reporting what breaks
/// the layout specification §9. `None` when the platform repository cannot be read from it.
pub(super) fn cluster_repos(value: &Value, file: &str, out: &mut Findings) -> Option<ClusterRepos> {
    let Value::Mapping(root) = value else {
        out.push(
            file,
            "§9",
            "the document must be a mapping whose only root key is `repo`",
        );
        return None;
    };
    check_only_root_key(root, "repo", "§9", file, out);
    let Some(Value::Mapping(repo)) = root.get("repo") else {
        out.push(
            file,
            "§9",
            "`repo` must be a mapping holding `catalog` and `platform`",
        );
        return None;
    };
    let catalog = check_role(repo, "catalog", file, out);
    let platform = check_role(repo, "platform", file, out);
    catalog?;
    platform
}

fn check_role(repo: &Mapping, role: &str, file: &str, out: &mut Findings) -> Option<ClusterRepos> {
    let Some(Value::Mapping(fields)) = repo.get(role) else {
        out.push(
            file,
            "§9",
            format!("`repo.{role}` is required and must be a mapping"),
        );
        return None;
    };
    let required = |name: &str, out: &mut Findings| match fields.get(name) {
        Some(Value::String(value)) if !value.is_empty() => Some(value.clone()),
        _ => {
            out.push(
                file,
                "§9",
                format!("`repo.{role}.{name}` is required and must be a non-empty string"),
            );
            None
        }
    };
    let url = required("url", out);
    let revision = required("revision", out);
    if let Some(url) = &url
        && !is_git_url(url)
    {
        out.push(
            file,
            "§9",
            format!(
                "`repo.{role}.url` `{}` is not a Git repository URL (§8.2)",
                without_credentials(url)
            ),
        );
    }
    let path = match fields.get("path") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(path)) => path.clone(),
        Some(other) => {
            out.push(
                file,
                "§9",
                format!("`repo.{role}.path` must be a string, found {}", kind(other)),
            );
            String::new()
        }
    };
    revision?;
    Some(ClusterRepos {
        platform_url: url?,
        platform_path: path,
    })
}

fn display(key: &Value) -> String {
    key.as_str().map_or_else(
        || serde_yaml_ng::to_string(key).map_or_else(|_| "?".to_owned(), |s| s.trim().to_owned()),
        ToOwned::to_owned,
    )
}

pub(super) fn kind(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "a boolean",
        Value::Number(_) => "a number",
        Value::String(_) => "a string",
        Value::Sequence(_) => "a sequence",
        Value::Mapping(_) => "a mapping",
        Value::Tagged(_) => "a tagged value",
    }
}

#[cfg(test)]
mod tests {
    use serde_yaml_ng::{Mapping, Value};

    use super::{ConfigLevel, Provenance, effective, resolve};

    fn merge(base: &mut Mapping, over: &Mapping) {
        super::merge(base, over, "", "", &mut Provenance::new());
    }

    fn mapping(yaml: &str) -> Mapping {
        serde_yaml_ng::from_str(yaml).unwrap()
    }

    fn level(yaml: &str) -> ConfigLevel {
        ConfigLevel::Override(mapping(yaml))
    }

    #[test]
    fn merges_mappings_recursively() {
        let mut base = mapping("managedNamespaceMetadata: {labels: {a: '1'}}\nnamespace: x");
        merge(
            &mut base,
            &mapping("managedNamespaceMetadata: {labels: {b: '2'}}"),
        );
        assert_eq!(
            base,
            mapping("managedNamespaceMetadata: {labels: {a: '1', b: '2'}}\nnamespace: x")
        );
    }

    #[test]
    fn replaces_scalars_and_sequences_whole() {
        let mut base = mapping("syncOptions: [A, B]\nrevision: main");
        merge(&mut base, &mapping("syncOptions: [C]\nrevision: v1"));
        assert_eq!(base, mapping("syncOptions: [C]\nrevision: v1"));
    }

    #[test]
    fn replaces_sequences_of_mappings_whole() {
        let mut base = mapping(
            "ignoreDifferences: [{kind: Secret, jsonPointers: [/data]}, {kind: ConfigMap}]",
        );
        merge(
            &mut base,
            &mapping("ignoreDifferences: [{kind: Secret, name: a}]"),
        );
        assert_eq!(
            base,
            mapping("ignoreDifferences: [{kind: Secret, name: a}]")
        );
    }

    #[test]
    fn empty_values_override_and_nulls_remove() {
        let mut base = mapping("syncOptions: [A]\nnamespace: x\nchart: c");
        merge(
            &mut base,
            &mapping("syncOptions: []\nnamespace: ''\nchart: null"),
        );
        assert_eq!(base, mapping("syncOptions: []\nnamespace: ''"));
    }

    #[test]
    fn nested_nulls_remove_only_their_key() {
        let mut base = mapping("managedNamespaceMetadata: {labels: {a: '1', b: '2'}}");
        merge(
            &mut base,
            &mapping("managedNamespaceMetadata: {labels: {a: null}}"),
        );
        assert_eq!(
            base,
            mapping("managedNamespaceMetadata: {labels: {b: '2'}}")
        );
    }

    #[test]
    fn a_null_removes_a_whole_mapping_until_set_again() {
        let levels = [
            level("managedNamespaceMetadata: {labels: {a: '1'}}"),
            level("managedNamespaceMetadata: null"),
            level("managedNamespaceMetadata: {labels: {b: '2'}}"),
        ];
        assert_eq!(effective(&levels[..2]), Mapping::new());
        assert_eq!(
            effective(&levels),
            mapping("managedNamespaceMetadata: {labels: {b: '2'}}")
        );
    }

    #[test]
    fn a_discarding_level_keeps_only_the_more_specific_ones() {
        let levels = [
            level("chart: c\nnamespace: x"),
            ConfigLevel::Discard,
            level("revision: v1"),
        ];
        assert_eq!(effective(&levels), mapping("revision: v1"));
    }

    #[test]
    fn nested_nulls_are_not_set() {
        let mut base = Mapping::new();
        merge(
            &mut base,
            &mapping("managedNamespaceMetadata: {labels: {a: null, b: '2'}}"),
        );
        assert_eq!(
            base,
            mapping("managedNamespaceMetadata: {labels: {b: '2'}}")
        );
        assert!(!base.contains_key(Value::from("chart")));
    }

    #[test]
    fn records_the_file_of_each_leaf() {
        let (catalogue, env) = (
            level("namespace: x\nmanagedNamespaceMetadata: {labels: {a.b/c: '1', d: '2'}}"),
            level("managedNamespaceMetadata: {labels: {d: '3'}}\nsyncOptions: [A]"),
        );
        let (_, provenance) = resolve([("cat", &catalogue), ("env", &env)]);
        let expected: Provenance = [
            ("/managedNamespaceMetadata/labels/a.b~1c", "cat"),
            ("/managedNamespaceMetadata/labels/d", "env"),
            ("/namespace", "cat"),
            ("/syncOptions", "env"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect();
        assert_eq!(provenance, expected);
    }

    #[test]
    fn forgets_the_provenance_of_what_null_and_discard_remove() {
        let (catalogue, env, instance) = (
            level("namespace: x\nlabels: {a: '1', b: '2'}"),
            level("labels: {a: null}"),
            ConfigLevel::Discard,
        );
        let (_, provenance) = resolve([("cat", &catalogue), ("env", &env)]);
        assert_eq!(
            provenance.keys().collect::<Vec<_>>(),
            ["/labels/b", "/namespace"]
        );
        let (effective, provenance) =
            resolve([("cat", &catalogue), ("env", &env), ("inst", &instance)]);
        assert!(effective.is_empty() && provenance.is_empty());
    }

    #[test]
    fn a_replaced_mapping_takes_the_provenance_of_its_new_leaves() {
        let (catalogue, env) = (level("labels: {a: '1'}"), level("labels: x"));
        let (_, provenance) = resolve([("cat", &catalogue), ("env", &env)]);
        assert_eq!(provenance.get("/labels").map(String::as_str), Some("env"));
        assert!(!provenance.contains_key("/labels/a"));
    }
}
