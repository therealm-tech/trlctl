//! Plain manifests: an app's `extra-manifests/` that is not Kustomize, an
//! instance's `manifests/`, the `.yaml` files of a catalogue source, and the
//! resources they declare.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::path::Path;

use anyhow::{Context, Result};
use serde::Deserialize;
use serde_yaml_ng::{Mapping, Value};
use tracing::debug;

use super::source::KUSTOMIZATION_FILES;
use super::{Findings, entries, is_dir, is_file, relative, unreadable};

/// The directory of an app's extra manifests (layout specification §6.8).
pub(crate) const EXTRA_MANIFESTS: &str = "extra-manifests";

/// The one kustomization file that makes `extra-manifests/` a Kustomize
/// directory (§6.8).
pub(crate) const KUSTOMIZATION: &str = "kustomization.yaml";

/// Whether `dir`, an app's `extra-manifests/`, is a Kustomize directory.
pub(crate) fn is_kustomize(dir: &Path) -> Result<bool> {
    is_file(&dir.join(KUSTOMIZATION))
}

/// Checks a directory of plain manifests read at any depth: no kustomization
/// file (§6.8, §7.3), and a warning for a `.yml` file, which is not read.
/// `what` names the directory in the messages.
pub(super) fn check_directory(
    root: &Path,
    dir: &Path,
    section: &str,
    what: &str,
    out: &mut Findings,
) -> Result<()> {
    if !is_dir(dir)? {
        return Ok(());
    }
    for entry in entries(dir)? {
        let path = entry.path();
        if is_dir(&path)? {
            check_directory(root, &path, section, what, out)?;
            continue;
        }
        let name = entry.file_name();
        if KUSTOMIZATION_FILES.iter().any(|k| name == *k) {
            out.push(
                &relative(root, &path),
                section,
                format!("{what} holds plain manifests and must not contain a kustomization file"),
            );
        } else if path.extension().is_some_and(|ext| ext == "yml") {
            out.warn(
                &relative(root, &path),
                Some(section),
                format!("not read: {what} deploys the `.yaml` files only"),
            );
        }
    }
    Ok(())
}

/// The `.yaml` files at any depth under `dir`, relative to `root`, sorted.
pub(crate) fn yaml_files(root: &Path, dir: &Path) -> Result<Vec<String>> {
    let mut files = Vec::new();
    if !is_dir(dir)? {
        return Ok(files);
    }
    for entry in entries(dir)? {
        let path = entry.path();
        if is_dir(&path)? {
            files.extend(yaml_files(root, &path)?);
        } else if is_yaml(&path) {
            files.push(relative(root, &path));
        }
    }
    files.sort();
    Ok(files)
}

/// The `.yaml` files directly in `dir`, relative to `root`, sorted.
fn direct_yaml_files(root: &Path, dir: &Path) -> Result<Vec<String>> {
    let mut files = Vec::new();
    for entry in entries(dir)? {
        let path = entry.path();
        if is_yaml(&path) && is_file(&path)? {
            files.push(relative(root, &path));
        }
    }
    files.sort();
    Ok(files)
}

fn is_yaml(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext == "yaml")
}

/// Whether the effective configuration of an instance deploys the extra
/// manifests of its app: only `false` keeps them out (§6.8).
pub(crate) fn deploys_extra_manifests(effective: &Mapping) -> bool {
    !matches!(effective.get("extraManifests"), Some(Value::Bool(false)))
}

/// A resource as Kubernetes tells it from another: API group, kind, namespace
/// and name. The version of `apiVersion` does not count.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Resource {
    group: String,
    kind: String,
    /// `None` for a resource that carries no namespace, in an instance that
    /// sets none.
    namespace: Option<String>,
    name: String,
}

impl fmt::Display for Resource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "`{}", self.kind)?;
        if !self.group.is_empty() {
            write!(f, ".{}", self.group)?;
        }
        write!(f, "/{}`", self.name)?;
        if let Some(namespace) = &self.namespace {
            write!(f, " in `{namespace}`")?;
        }
        Ok(())
    }
}

/// A set of plain manifests one instance deploys.
struct Manifests<'a> {
    root: &'a Path,
    files: Vec<String>,
}

impl Manifests<'_> {
    /// Each resource the files declare, with the file declaring it; a
    /// resource without a namespace lands in `namespace` (§8.4).
    fn resources(&self, namespace: Option<&str>) -> Result<BTreeMap<Resource, &str>> {
        let mut resources = BTreeMap::new();
        for file in &self.files {
            let path = self.root.join(file);
            let text = fs::read_to_string(&path).with_context(|| unreadable(&path))?;
            for document in serde_yaml_ng::Deserializer::from_str(&text) {
                let value = match Value::deserialize(document) {
                    Ok(value) => value,
                    Err(error) => {
                        debug!(path = %path.display(), %error, "manifest unparsable: resources not compared");
                        break;
                    }
                };
                if let Some(resource) = resource(&value, namespace) {
                    resources.entry(resource).or_insert(file.as_str());
                }
            }
        }
        Ok(resources)
    }
}

fn text(value: Option<&Value>) -> Option<&str> {
    value.and_then(Value::as_str).filter(|s| !s.is_empty())
}

fn resource(document: &Value, namespace: Option<&str>) -> Option<Resource> {
    let api_version = text(document.get("apiVersion"))?;
    let kind = text(document.get("kind"))?;
    let metadata = document.get("metadata");
    let name = text(metadata.and_then(|m| m.get("name")))?;
    let own = text(metadata.and_then(|m| m.get("namespace")));
    Some(Resource {
        group: api_version
            .rsplit_once('/')
            .map_or("", |(group, _)| group)
            .to_owned(),
        kind: kind.to_owned(),
        namespace: own.or(namespace).map(str::to_owned),
        name: name.to_owned(),
    })
}

/// One instance, as the check of what it deploys needs it.
pub(super) struct Instance<'a> {
    pub catalog: &'a Path,
    pub platform: &'a Path,
    pub app: &'a str,
    /// The instance directory.
    pub dir: &'a Path,
    pub effective: &'a Mapping,
}

/// Layout specification §6.8, §7.3: the plain manifests an instance deploys
/// alongside its source declare no resource twice. Of the source, only the
/// `.yaml` files of a catalogue directory that is not Kustomize are known
/// without rendering it, and of the extra manifests, only those of a
/// directory that is not Kustomize.
pub(super) fn check_conflicts(instance: &Instance, out: &mut Findings) -> Result<()> {
    let namespace = instance.effective.get("namespace").and_then(Value::as_str);
    let source = source_manifests(instance)?;
    let dir = instance
        .catalog
        .join("apps")
        .join(instance.app)
        .join(EXTRA_MANIFESTS);
    let extra = if deploys_extra_manifests(instance.effective) && !is_kustomize(&dir)? {
        yaml_files(instance.catalog, &dir)?
    } else {
        Vec::new()
    };
    let extra = Manifests {
        root: instance.catalog,
        files: extra,
    };
    let own = Manifests {
        root: instance.platform,
        files: yaml_files(instance.platform, &instance.dir.join("manifests"))?,
    };
    let source = source.resources(namespace)?;
    let extra = extra.resources(namespace)?;
    let own = own.resources(namespace)?;
    report(&extra, &source, "§6.8", "the source", out);
    report(&own, &source, "§7.3", "the source", out);
    report(&own, &extra, "§7.3", "the extra manifests", out);
    Ok(())
}

/// The plain `.yaml` files of a source held by the repo catalogue other than
/// a chart or a Kustomize directory: those directly in it (§8.3).
fn source_manifests<'a>(instance: &Instance<'a>) -> Result<Manifests<'a>> {
    let mut manifests = Manifests {
        root: instance.catalog,
        files: Vec::new(),
    };
    let set = |key| instance.effective.get(key).is_some_and(|v| !v.is_null());
    if set("chart") || set("url") {
        return Ok(manifests);
    }
    let Some(path) = instance.effective.get("path").and_then(Value::as_str) else {
        return Ok(manifests);
    };
    let app = instance.app;
    if path != format!("apps/{app}/manifests") && path != format!("apps/{app}/jsonnet") {
        return Ok(manifests);
    }
    let dir = instance.catalog.join(path);
    if !is_dir(&dir)? {
        return Ok(manifests);
    }
    for name in KUSTOMIZATION_FILES {
        if is_file(&dir.join(name))? {
            return Ok(manifests);
        }
    }
    manifests.files = direct_yaml_files(instance.catalog, &dir)?;
    Ok(manifests)
}

/// An error on each file of `deployed` declaring a resource that `against`
/// also declares.
fn report(
    deployed: &BTreeMap<Resource, &str>,
    against: &BTreeMap<Resource, &str>,
    section: &str,
    what: &str,
    out: &mut Findings,
) {
    for (resource, file) in deployed {
        if let Some(other) = against.get(resource) {
            out.push(
                file,
                section,
                format!("{resource} is also declared by {what}, in `{other}`"),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_yaml_ng::Value;

    use super::resource;

    fn parse(text: &str) -> Value {
        serde_yaml_ng::from_str(text).unwrap()
    }

    #[test]
    fn identifies_a_resource_by_group_kind_namespace_and_name() {
        let policy = parse(
            "apiVersion: networking.k8s.io/v1\nkind: NetworkPolicy\nmetadata:\n  name: deny\n",
        );
        assert_eq!(
            resource(&policy, Some("web")).unwrap().to_string(),
            "`NetworkPolicy.networking.k8s.io/deny` in `web`"
        );
        let core = parse("apiVersion: v1\nkind: ConfigMap\nmetadata:\n  name: c\n  namespace: a\n");
        assert_eq!(
            resource(&core, Some("web")).unwrap().to_string(),
            "`ConfigMap/c` in `a`"
        );
        assert_eq!(
            resource(&core, None).unwrap(),
            resource(
                &parse("apiVersion: v2\nkind: ConfigMap\nmetadata:\n  name: c\n  namespace: a\n"),
                None
            )
            .unwrap()
        );
    }

    #[test]
    fn skips_a_document_that_names_no_resource() {
        assert!(resource(&parse("kind: ConfigMap\nmetadata:\n  name: c\n"), None).is_none());
        assert!(resource(&parse("apiVersion: v1\nkind: ConfigMap\n"), None).is_none());
        assert!(resource(&Value::Null, None).is_none());
    }
}
