use std::fs;
use std::io;
use std::path::Path;

use anyhow::{Context, Result};
use serde_yaml_ng::{Mapping, Value};
use tracing::debug;

use super::{Findings, unreadable};
use crate::urls::{is_git_url, without_credentials};

/// The `app.yaml` fields whose type is a string (layout specification §8.1).
pub(super) const STRING_FIELDS: [&str; 6] =
    ["url", "chart", "path", "revision", "project", "namespace"];

pub(super) enum Loaded {
    Missing,
    Unparsable(String),
    Value(Value),
}

pub(super) fn load(path: &Path) -> Result<Loaded> {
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

/// What one `app.yaml` level brings to the effective configuration.
pub(super) enum AppLevel {
    /// `app: null`, which discards the less specific levels.
    Discard,
    /// Empty when the level contributes nothing.
    Override(Mapping),
}

impl AppLevel {
    pub(super) fn nothing() -> Self {
        Self::Override(Mapping::new())
    }
}

/// The level an `app.yaml` document describes, after reporting what breaks
/// the layout specification §8.1.
pub(super) fn app_level(value: &Value, file: &str, out: &mut Findings) -> AppLevel {
    let root = match value {
        Value::Null => return AppLevel::nothing(),
        Value::Mapping(root) => root,
        _ => {
            out.push(
                file,
                "§8.1",
                "the document must be a mapping whose only root key is `app`",
            );
            return AppLevel::nothing();
        }
    };
    for key in root.keys().filter(|key| key.as_str() != Some("app")) {
        out.push(
            file,
            "§8.1",
            format!(
                "root key `{}` is not allowed: `app` is the only root key",
                display(key)
            ),
        );
    }
    match root.get("app") {
        None => AppLevel::nothing(),
        Some(Value::Null) => AppLevel::Discard,
        Some(Value::Mapping(app)) => {
            check_field_types(app, file, out);
            AppLevel::Override(app.clone())
        }
        Some(other) => {
            out.push(
                file,
                "§8.1",
                format!("`app` must be a mapping, found {}", kind(other)),
            );
            AppLevel::nothing()
        }
    }
}

fn check_field_types(app: &Mapping, file: &str, out: &mut Findings) {
    for field in STRING_FIELDS {
        match app.get(field) {
            None | Some(Value::Null | Value::String(_)) => {}
            Some(other) => out.push(
                file,
                "§8.1",
                format!("`{field}` must be a string, found {}", kind(other)),
            ),
        }
    }
    match app.get("syncOptions") {
        None | Some(Value::Null) => {}
        Some(Value::Sequence(items)) if items.iter().all(Value::is_string) => {}
        Some(_) => out.push(file, "§8.1", "`syncOptions` must be a sequence of strings"),
    }
    match app.get("ignoreDifferences") {
        None | Some(Value::Null) => {}
        Some(Value::Sequence(items)) if items.iter().all(Value::is_mapping) => {}
        Some(_) => out.push(
            file,
            "§8.1",
            "`ignoreDifferences` must be a sequence of mappings",
        ),
    }
    match app.get("managedNamespaceMetadata") {
        None | Some(Value::Null | Value::Mapping(_)) => {}
        Some(other) => out.push(
            file,
            "§8.1",
            format!(
                "`managedNamespaceMetadata` must be a mapping, found {}",
                kind(other)
            ),
        ),
    }
    match app.get("dependencies") {
        None | Some(Value::Null) => {}
        Some(Value::Mapping(entries)) => check_dependency_types(entries, file, out),
        Some(other) => out.push(
            file,
            "§8.1",
            format!("`dependencies` must be a mapping, found {}", kind(other)),
        ),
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
pub(super) fn effective<'a>(levels: impl IntoIterator<Item = &'a AppLevel>) -> Mapping {
    let mut effective = Mapping::new();
    for level in levels {
        match level {
            AppLevel::Discard => effective.clear(),
            AppLevel::Override(app) => merge(&mut effective, app),
        }
    }
    effective
}

/// Overrides `base` with `over`: mappings combine key by key, a null value
/// removes the key, and anything else replaces.
fn merge(base: &mut Mapping, over: &Mapping) {
    for (key, value) in over {
        if value.is_null() {
            base.remove(key);
            continue;
        }
        match (base.get_mut(key), value) {
            (Some(Value::Mapping(below)), Value::Mapping(above)) => merge(below, above),
            _ => {
                base.insert(key.clone(), without_nulls(value));
            }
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
    for key in root.keys().filter(|key| key.as_str() != Some("repo")) {
        out.push(
            file,
            "§9",
            format!(
                "root key `{}` is not allowed: `repo` is the only root key",
                display(key)
            ),
        );
    }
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

fn kind(value: &Value) -> &'static str {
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

    use super::{AppLevel, effective, merge};

    fn mapping(yaml: &str) -> Mapping {
        serde_yaml_ng::from_str(yaml).unwrap()
    }

    fn level(yaml: &str) -> AppLevel {
        AppLevel::Override(mapping(yaml))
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
            AppLevel::Discard,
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
}
