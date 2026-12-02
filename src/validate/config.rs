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
    match app.get("extraManifests") {
        None | Some(Value::Null | Value::Bool(_)) => {}
        Some(other) => out.push(
            file,
            "§8.1",
            format!(
                "`extraManifests` must be a YAML boolean, `true` or `false`, found {}",
                kind(other)
            ),
        ),
    }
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
    let mut effective = Mapping::new();
    for level in levels {
        match level {
            ConfigLevel::Discard => effective.clear(),
            ConfigLevel::Override(fields) => merge(&mut effective, fields, "", &mut ()),
        }
    }
    effective
}

/// The file each value of an effective configuration comes from, keyed by
/// the JSON Pointer (RFC 6901) of each leaf: a scalar, a sequence or an
/// empty mapping.
pub(crate) type Provenance = BTreeMap<String, String>;

/// A level file setting a leaf.
#[derive(Debug)]
pub(crate) struct Step<L> {
    pub file: String,
    pub level: L,
    pub value: Value,
}

/// The files that set each leaf since its key was last removed, least
/// specific first, keyed like [`Provenance`]: the last one sets the
/// effective value.
pub(crate) type History<L> = BTreeMap<String, Vec<Step<L>>>;

pub(crate) struct Resolution<L> {
    pub effective: Mapping,
    pub history: History<L>,
}

impl<L> Resolution<L> {
    pub(crate) fn provenance(&self) -> Provenance {
        self.history
            .iter()
            .filter_map(|(pointer, steps)| Some((pointer.clone(), steps.last()?.file.clone())))
            .collect()
    }
}

/// The effective configuration of `levels`, each given with its file and
/// its level, from least to most specific, and the history of its values.
pub(crate) fn resolve<'f, 'c, L: Copy>(
    levels: impl IntoIterator<Item = (&'f str, L, &'c ConfigLevel)>,
) -> Resolution<L> {
    let mut effective = Mapping::new();
    let mut history = History::new();
    for (file, level, config) in levels {
        match config {
            ConfigLevel::Discard => {
                effective.clear();
                history.clear();
            }
            ConfigLevel::Override(fields) => {
                let mut recorder = Recorder {
                    history: &mut history,
                    file,
                    level,
                };
                merge(&mut effective, fields, "", &mut recorder);
            }
        }
    }
    Resolution { effective, history }
}

/// What a merge reports about the leaves it sets and removes.
trait Track {
    /// `pointer` and everything below it are no longer set.
    fn forget(&mut self, pointer: &str);
    /// Everything below `pointer` is no longer set.
    fn forget_below(&mut self, pointer: &str);
    /// The leaf at `pointer` is set to `value`.
    fn set(&mut self, pointer: &str, value: &Value);
}

/// Tracks nothing, for a merge that only needs the effective configuration.
impl Track for () {
    fn forget(&mut self, _: &str) {}
    fn forget_below(&mut self, _: &str) {}
    fn set(&mut self, _: &str, _: &Value) {}
}

struct Recorder<'h, 'f, L> {
    history: &'h mut History<L>,
    file: &'f str,
    level: L,
}

impl<L: Copy> Track for Recorder<'_, '_, L> {
    fn forget(&mut self, pointer: &str) {
        self.history.remove(pointer);
        self.forget_below(pointer);
    }

    fn forget_below(&mut self, pointer: &str) {
        let below = format!("{pointer}/");
        self.history.retain(|key, _| !key.starts_with(&below));
    }

    fn set(&mut self, pointer: &str, value: &Value) {
        self.history
            .entry(pointer.to_owned())
            .or_default()
            .push(Step {
                file: self.file.to_owned(),
                level: self.level,
                value: value.clone(),
            });
    }
}

/// Overrides `base` with `over`: mappings combine key by key, a null value
/// removes the key, and anything else replaces.
fn merge(base: &mut Mapping, over: &Mapping, prefix: &str, track: &mut impl Track) {
    for (key, value) in over {
        let pointer = format!("{prefix}/{}", pointer_token(&display(key)));
        if value.is_null() {
            base.remove(key);
            track.forget(&pointer);
            continue;
        }
        // An empty mapping is a leaf: what replaces it is set, not merged.
        if let (Some(Value::Mapping(below)), Value::Mapping(above)) = (base.get_mut(key), value)
            && !below.is_empty()
        {
            merge(below, above, &pointer, track);
        } else {
            let value = without_nulls(value);
            if is_leaf(&value) {
                track.forget_below(&pointer);
            } else {
                track.forget(&pointer);
            }
            record(&value, &pointer, track);
            base.insert(key.clone(), value);
        }
    }
}

/// `key` as a JSON Pointer (RFC 6901) token.
pub(crate) fn pointer_token(key: &str) -> String {
    key.replace('~', "~0").replace('/', "~1")
}

fn is_leaf(value: &Value) -> bool {
    !matches!(value, Value::Mapping(mapping) if !mapping.is_empty())
}

fn record(value: &Value, pointer: &str, track: &mut impl Track) {
    match value {
        Value::Mapping(mapping) if !mapping.is_empty() => {
            for (key, value) in mapping {
                record(
                    value,
                    &format!("{pointer}/{}", pointer_token(&display(key))),
                    track,
                );
            }
        }
        _ => track.set(pointer, value),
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

pub(crate) fn display(key: &Value) -> String {
    key.as_str().map_or_else(
        || serde_yaml_ng::to_string(key).map_or_else(|_| "?".to_owned(), |s| s.trim().to_owned()),
        ToOwned::to_owned,
    )
}

pub(crate) fn kind(value: &Value) -> &'static str {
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

    use super::{ConfigLevel, Provenance, Resolution, effective, resolve};

    fn merge(base: &mut Mapping, over: &Mapping) {
        super::merge(base, over, "", &mut ());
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

    /// Resolves `levels`, each named by its file, which also stands for its
    /// level, after checking that every history ends on its effective value.
    fn resolution<'a>(levels: &[(&'a str, &ConfigLevel)]) -> Resolution<&'a str> {
        let resolution = resolve(levels.iter().map(|&(file, level)| (file, file, level)));
        let effective = serde_json::to_value(Value::Mapping(resolution.effective.clone())).unwrap();
        for (pointer, steps) in &resolution.history {
            let last = steps.last().expect("a history is never empty");
            assert_eq!(last.level, last.file.as_str());
            assert_eq!(
                effective.pointer(pointer),
                Some(&serde_json::to_value(&last.value).unwrap()),
                "{pointer} does not end on its effective value"
            );
        }
        resolution
    }

    fn chain<'a>(resolution: &'a Resolution<&str>, pointer: &str) -> Vec<(&'a str, Value)> {
        resolution.history[pointer]
            .iter()
            .map(|step| (step.file.as_str(), step.value.clone()))
            .collect()
    }

    fn steps<'a>(steps: &[(&'a str, &str)]) -> Vec<(&'a str, Value)> {
        steps
            .iter()
            .map(|&(file, yaml)| (file, serde_yaml_ng::from_str(yaml).unwrap()))
            .collect()
    }

    fn pointers<'a>(resolution: &'a Resolution<&str>) -> Vec<&'a str> {
        resolution.history.keys().map(String::as_str).collect()
    }

    #[test]
    fn records_the_file_of_each_leaf() {
        let (catalogue, env) = (
            level("namespace: x\nmanagedNamespaceMetadata: {labels: {a.b/c: '1', d: '2'}}"),
            level("managedNamespaceMetadata: {labels: {d: '3'}}\nsyncOptions: [A]"),
        );
        let provenance = resolution(&[("cat", &catalogue), ("env", &env)]).provenance();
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
        let provenance = resolution(&[("cat", &catalogue), ("env", &env)]).provenance();
        assert_eq!(
            provenance.keys().collect::<Vec<_>>(),
            ["/labels/b", "/namespace"]
        );
        let resolution = resolution(&[("cat", &catalogue), ("env", &env), ("inst", &instance)]);
        assert!(resolution.effective.is_empty() && resolution.provenance().is_empty());
    }

    #[test]
    fn a_replaced_mapping_takes_the_provenance_of_its_new_leaves() {
        let (catalogue, env) = (level("labels: {a: '1'}"), level("labels: x"));
        let provenance = resolution(&[("cat", &catalogue), ("env", &env)]).provenance();
        assert_eq!(provenance.get("/labels").map(String::as_str), Some("env"));
        assert!(!provenance.contains_key("/labels/a"));
    }

    #[test]
    fn chains_the_files_that_set_a_leaf() {
        let (catalogue, env, cluster, instance) = (
            level("revision: 7.4.0\nnamespace: x"),
            level("revision: 7.5.0"),
            level("namespace: y"),
            level("revision: 7.5.0"),
        );
        let resolution = resolution(&[
            ("cat", &catalogue),
            ("env", &env),
            ("cluster", &cluster),
            ("inst", &instance),
        ]);
        assert_eq!(
            chain(&resolution, "/revision"),
            steps(&[("cat", "7.4.0"), ("env", "7.5.0"), ("inst", "7.5.0")])
        );
        assert_eq!(
            chain(&resolution, "/namespace"),
            steps(&[("cat", "x"), ("cluster", "y")])
        );
    }

    #[test]
    fn chains_nested_leaves_separately() {
        let (catalogue, env) = (level("labels: {a: '1', b: '2'}"), level("labels: {b: '3'}"));
        let resolution = resolution(&[("cat", &catalogue), ("env", &env)]);
        assert_eq!(pointers(&resolution), ["/labels/a", "/labels/b"]);
        assert_eq!(chain(&resolution, "/labels/a"), steps(&[("cat", "'1'")]));
        assert_eq!(
            chain(&resolution, "/labels/b"),
            steps(&[("cat", "'2'"), ("env", "'3'")])
        );
    }

    #[test]
    fn a_discarding_level_starts_every_chain_over() {
        let (catalogue, env, instance) = (
            level("revision: v1\nnamespace: x"),
            ConfigLevel::Discard,
            level("revision: v2"),
        );
        let resolution = resolution(&[("cat", &catalogue), ("env", &env), ("inst", &instance)]);
        assert_eq!(pointers(&resolution), ["/revision"]);
        assert_eq!(chain(&resolution, "/revision"), steps(&[("inst", "v2")]));
    }

    #[test]
    fn a_null_starts_the_chain_of_what_it_removes_over() {
        let (catalogue, env, cluster, instance) = (
            level("revision: v1\nlabels: {a: '1', b: '2'}"),
            level("revision: null\nlabels: null"),
            level("revision: v2\nlabels: {b: '3'}"),
            level("revision: v3"),
        );
        let removed = resolution(&[("cat", &catalogue), ("env", &env)]);
        assert!(removed.history.is_empty());
        let resolution = resolution(&[
            ("cat", &catalogue),
            ("env", &env),
            ("cluster", &cluster),
            ("inst", &instance),
        ]);
        assert_eq!(pointers(&resolution), ["/labels/b", "/revision"]);
        assert_eq!(
            chain(&resolution, "/revision"),
            steps(&[("cluster", "v2"), ("inst", "v3")])
        );
        assert_eq!(
            chain(&resolution, "/labels/b"),
            steps(&[("cluster", "'3'")])
        );
    }

    #[test]
    fn a_nested_null_starts_only_its_own_chain_over() {
        let (catalogue, env, instance) = (
            level("labels: {a: '1', b: '2'}"),
            level("labels: {a: null, b: '3'}"),
            level("labels: {a: '4'}"),
        );
        let resolution = resolution(&[("cat", &catalogue), ("env", &env), ("inst", &instance)]);
        assert_eq!(chain(&resolution, "/labels/a"), steps(&[("inst", "'4'")]));
        assert_eq!(
            chain(&resolution, "/labels/b"),
            steps(&[("cat", "'2'"), ("env", "'3'")])
        );
    }

    #[test]
    fn a_mapping_replacing_a_leaf_starts_chains_below_it() {
        for leaf in ["x", "[A, B]"] {
            let (catalogue, env, instance) = (
                level(&format!("labels: {leaf}")),
                level("labels: {a: '1'}"),
                level("labels: {a: '2'}"),
            );
            let resolution = resolution(&[("cat", &catalogue), ("env", &env), ("inst", &instance)]);
            assert_eq!(pointers(&resolution), ["/labels/a"]);
            assert_eq!(
                chain(&resolution, "/labels/a"),
                steps(&[("env", "'1'"), ("inst", "'2'")])
            );
        }
    }

    #[test]
    fn a_leaf_replacing_a_mapping_starts_its_own_chain() {
        for leaf in ["x", "[A, B]"] {
            let (catalogue, env, instance) = (
                level("labels: {a: '1', b: '2'}"),
                level(&format!("labels: {leaf}")),
                level("labels: y"),
            );
            let resolution = resolution(&[("cat", &catalogue), ("env", &env), ("inst", &instance)]);
            assert_eq!(pointers(&resolution), ["/labels"]);
            assert_eq!(
                chain(&resolution, "/labels"),
                steps(&[("env", leaf), ("inst", "y")])
            );
        }
    }

    #[test]
    fn a_sequence_is_one_leaf_replaced_whole() {
        let (catalogue, env, instance) = (
            level("syncOptions: [A, B]"),
            level("syncOptions: x"),
            level("syncOptions: [C, {d: e}]"),
        );
        let resolution = resolution(&[("cat", &catalogue), ("env", &env), ("inst", &instance)]);
        assert_eq!(pointers(&resolution), ["/syncOptions"]);
        assert_eq!(
            chain(&resolution, "/syncOptions"),
            steps(&[("cat", "[A, B]"), ("env", "x"), ("inst", "[C, {d: e}]")])
        );
    }

    #[test]
    fn an_empty_mapping_is_a_leaf_until_a_key_lands_in_it() {
        let (empty, filled, scalar) = (
            level("labels: {}"),
            level("labels: {a: '1'}"),
            level("labels: x"),
        );
        let resolution_of = |levels: &[&ConfigLevel]| {
            let named: Vec<(&str, &ConfigLevel)> = ["cat", "env", "inst"]
                .into_iter()
                .zip(levels.iter().copied())
                .collect();
            resolution(&named)
        };

        let set_again = resolution_of(&[&empty, &empty]);
        assert_eq!(
            chain(&set_again, "/labels"),
            steps(&[("cat", "{}"), ("env", "{}")])
        );

        let filled_in = resolution_of(&[&empty, &filled]);
        assert_eq!(pointers(&filled_in), ["/labels/a"]);
        assert_eq!(chain(&filled_in, "/labels/a"), steps(&[("env", "'1'")]));

        let merged_away = resolution_of(&[&filled, &empty]);
        assert_eq!(chain(&merged_away, "/labels/a"), steps(&[("cat", "'1'")]));

        let replaced = resolution_of(&[&scalar, &empty, &scalar]);
        assert_eq!(
            chain(&replaced, "/labels"),
            steps(&[("cat", "x"), ("env", "{}"), ("inst", "x")])
        );
    }
}
