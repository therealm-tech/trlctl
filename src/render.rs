//! `trlctl render`: the objects each instance deploys (layout specification
//! §10.4), rendered by the binaries the deploying system runs.

mod cache;
pub mod objects;
pub mod tools;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde_yaml_ng::Value;
use tracing::debug;

use self::cache::Cache;
pub use self::objects::Object;
use self::objects::{from_json, from_yaml};
pub use self::tools::{Binaries, Capabilities, Tools};
use crate::docs::export::kind_by_content;
use crate::docs::model::{Export, Instance, Level};
use crate::names::shortened;
use crate::output::{self, unwritable};
use crate::validate::source::normalise;
use crate::validate::{entries, is_dir, is_file, relative, unreadable};

/// What a deploying system decides that the layout does not.
pub struct Options<'a> {
    /// Where the charts and Git sources fetched are kept between runs.
    pub cache: &'a Path,
    pub capabilities: Capabilities,
}

/// The objects one instance deploys.
#[derive(Debug, Clone)]
pub struct Rendered {
    pub cluster: String,
    pub env: String,
    pub app: String,
    pub instance: String,
    /// The namespace of the effective configuration, which the objects that
    /// carry none and are namespaced deploy into (§8.4).
    pub namespace: Option<String>,
    /// Sorted by [`Object::file_name`], which no two of them share.
    pub objects: Vec<Object>,
}

impl Rendered {
    /// `<cluster>/<env>/<app>/<instance>`, the instance's id and directory.
    #[must_use]
    pub fn id(&self) -> String {
        format!(
            "{}/{}/{}/{}",
            self.cluster, self.env, self.app, self.instance
        )
    }
}

/// Renders every instance of `model`, the layout
/// [`export`](crate::docs::export::export) resolved from `catalog` and
/// `platform`, in the order of their ids.
///
/// # Errors
///
/// When a file cannot be read, a source cannot be fetched or rendered, a
/// manifest is not a Kubernetes object, or an instance deploys one object
/// twice.
pub fn render(
    model: &Export,
    catalog: &Path,
    platform: &Path,
    options: &Options,
    tools: &impl Tools,
) -> Result<Vec<Rendered>> {
    let renderer = Renderer {
        catalog,
        platform,
        options,
        tools,
        cache: Cache::new(options.cache, tools),
    };
    model
        .instances
        .values()
        .map(|instance| renderer.instance(instance))
        .collect()
}

/// Writes each object of `rendered` to `<out>/<cluster>/<env>/<app>/<instance>/`,
/// and returns the files written, relative to `out`.
///
/// # Errors
///
/// As [`output::check`] refuses `out`, and when a file cannot be written.
pub fn write(
    rendered: &[Rendered],
    out: &Path,
    clean: bool,
    catalog: &Path,
    platform: &Path,
) -> Result<Vec<PathBuf>> {
    output::check(out, &[catalog, platform], clean)?;
    let mut folded = BTreeMap::new();
    for instance in rendered {
        for object in &instance.objects {
            let file = format!("{}/{}", instance.id(), object.file_name());
            // A case-insensitive file system, macOS's by default, would write
            // both objects to one file.
            if let Some(other) = folded.insert(file.to_lowercase(), file.clone()) {
                bail!(
                    "{other} and {file} differ only by case: a case-sensitive file system can write both"
                );
            }
        }
    }
    output::prepare(out, clean)?;
    let mut written = Vec::new();
    for instance in rendered {
        for object in &instance.objects {
            let file = format!("{}/{}", instance.id(), object.file_name());
            output::write(out, &file, &object.to_yaml()?)?;
            written.push(PathBuf::from(file));
        }
    }
    debug!(count = written.len(), out = %out.display(), "manifests written");
    Ok(written)
}

struct Renderer<'a, T> {
    catalog: &'a Path,
    platform: &'a Path,
    options: &'a Options<'a>,
    tools: &'a T,
    cache: Cache<'a, T>,
}

impl<T: Tools> Renderer<'_, T> {
    fn instance(&self, instance: &Instance) -> Result<Rendered> {
        let id = format!(
            "{}/{}/{}/{}",
            instance.cluster, instance.env, instance.app, instance.instance
        );
        let mut objects = self
            .source(instance)
            .with_context(|| format!("{id}: cannot render the source"))?;
        for file in &instance.extra_manifests {
            objects.extend(read_yaml(self.catalog, file)?);
        }
        if let Some(kustomization) = &instance.extra_manifests_kustomization {
            let file = self.catalog.join(kustomization);
            let dir = file.parent().unwrap_or(&file);
            let output = self
                .tools
                .kustomize_build(dir)
                .with_context(|| format!("{id}: cannot render the extra manifests"))?;
            objects.extend(from_yaml(
                &output,
                &format!("`kustomize build` of {}", relative(self.catalog, dir)),
            )?);
        }
        for file in &instance.manifests {
            objects.extend(read_yaml(self.platform, file)?);
        }
        let namespace = namespace(instance);
        let mut identities = BTreeSet::new();
        let mut by_file = BTreeMap::new();
        for object in objects {
            // An object without a namespace lands in the instance's (§8.4),
            // where it is the same as one that names it.
            let identity = (
                object.group().to_owned(),
                object.kind.clone(),
                object
                    .namespace
                    .as_deref()
                    .or(namespace)
                    .map(ToOwned::to_owned),
                object.name.clone(),
            );
            let file = object.file_name();
            if !identities.insert(identity) || by_file.insert(file.clone(), object).is_some() {
                bail!(
                    "{id}: §6.8, §7.3: {file} is declared twice, by the source, `extra-manifests/` or `manifests/`"
                );
            }
        }
        debug!(%id, objects = by_file.len(), "instance rendered");
        Ok(Rendered {
            cluster: instance.cluster.clone(),
            env: instance.env.clone(),
            app: instance.app.clone(),
            instance: instance.instance.clone(),
            namespace: namespace.map(ToOwned::to_owned),
            objects: by_file.into_values().collect(),
        })
    }

    fn source(&self, instance: &Instance) -> Result<Vec<Object>> {
        let source = &instance.source;
        let path = source.path.as_deref().unwrap_or_default();
        if let Some(chart) = &source.chart {
            let dir = self
                .cache
                .chart(&source.repository, chart, &source.revision)?;
            return self.helm(instance, &dir);
        }
        if !source.held_by_catalog {
            let tree = normalise(&self.cache.git(&source.repository, &source.revision)?);
            let dir = normalise(&tree.join(path));
            let origin = format!("{}@{}:{path}", source.repository, source.revision);
            if !dir.starts_with(&tree) || !is_dir(&dir)? {
                bail!("{origin} is not a directory of the repository");
            }
            if is_file(&dir.join("Chart.yaml"))? {
                bail!("§8.3: {origin} holds a `Chart.yaml`: set `chart`, not `path`");
            }
            return self.by_kind(kind_by_content(&dir)?, &dir, &[], &origin);
        }
        let dir = self.catalog.join(path);
        match source.kind.as_deref() {
            Some("helm") => self.catalogue_chart(instance, path),
            Some("jsonnet") if path == format!("apps/{}/jsonnet", instance.app) => {
                // Section 6.7's order, first to last; `jsonnet` searches the
                // last `--jpath` first.
                let libraries = [dir.clone(), self.catalog.join("lib")];
                self.by_kind("jsonnet", &dir, &libraries, path)
            }
            Some(kind) => self.by_kind(kind, &dir, &[], path),
            None => bail!("{path}: a source of no type"),
        }
    }

    /// A chart of the repo catalogue. One that lists dependencies gets them
    /// in a copy of its app directory, which its `file://` dependencies may
    /// reach (§8.2), so the checkout is never written to.
    fn catalogue_chart(&self, instance: &Instance, path: &str) -> Result<Vec<Object>> {
        let chart = self.catalog.join(path);
        if !has_dependencies(&chart)? {
            return self.helm(instance, &chart);
        }
        fs::create_dir_all(self.options.cache).with_context(|| unwritable(self.options.cache))?;
        let copy = tempfile::tempdir_in(self.options.cache)
            .with_context(|| unwritable(self.options.cache))?;
        let app_dir = format!("apps/{}", instance.app);
        copy_dir(&self.catalog.join(&app_dir), &copy.path().join(&app_dir))?;
        let chart = copy.path().join(path);
        self.tools.helm_dependency_build(&chart)?;
        self.helm(instance, &chart)
    }

    fn helm(&self, instance: &Instance, chart: &Path) -> Result<Vec<Object>> {
        let values: Vec<PathBuf> = instance
            .values_files
            .iter()
            .map(|file| match file.level {
                Level::Catalogue => self.catalog.join(&file.path),
                _ => self.platform.join(&file.path),
            })
            .collect();
        // Argo CD's repo server has no kubeconfig, so Helm falls back to
        // `default`; passing it keeps the user's kubeconfig out of the output.
        let namespace = namespace(instance).unwrap_or("default");
        let release = shortened(&instance.app);
        let output = self.tools.helm_template(
            &release,
            chart,
            namespace,
            &values,
            &self.options.capabilities,
        )?;
        from_yaml(&output, &format!("`helm template` of {}", chart.display()))
    }

    /// A Kustomize, Jsonnet or plain-manifests source (§8.3) in `dir`.
    fn by_kind(
        &self,
        kind: &str,
        dir: &Path,
        libraries: &[PathBuf],
        origin: &str,
    ) -> Result<Vec<Object>> {
        if kind == "kustomize" {
            let output = self.tools.kustomize_build(dir)?;
            return from_yaml(&output, &format!("`kustomize build` of {origin}"));
        }
        let mut objects = Vec::new();
        for file in files_in(dir)? {
            let name = relative(dir, &file);
            let origin = format!("{origin}/{name}");
            let extension = file.extension().unwrap_or_default();
            if kind == "jsonnet" && extension == "jsonnet" {
                let output = self.tools.jsonnet(&file, libraries)?;
                objects.extend(from_json(&output, &origin)?);
            } else if extension == "yaml" {
                let text = fs::read_to_string(&file).with_context(|| unreadable(&file))?;
                objects.extend(from_yaml(&text, &origin)?);
            }
        }
        Ok(objects)
    }
}

fn read_yaml(root: &Path, file: &str) -> Result<Vec<Object>> {
    let path = root.join(file);
    let text = fs::read_to_string(&path).with_context(|| unreadable(&path))?;
    from_yaml(&text, file)
}

fn namespace(instance: &Instance) -> Option<&str> {
    instance
        .config
        .effective
        .get("namespace")
        .and_then(serde_json::Value::as_str)
}

/// The files directly in `dir`, sorted.
fn files_in(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    for entry in entries(dir)? {
        let path = entry.path();
        if is_file(&path)? {
            files.push(path);
        }
    }
    files.sort();
    Ok(files)
}

/// Whether `chart` lists dependencies: in its `Chart.yaml`, or in the
/// `requirements.yaml` of an `apiVersion: v1` chart.
fn has_dependencies(chart: &Path) -> Result<bool> {
    for file in ["Chart.yaml", "requirements.yaml"] {
        let path = chart.join(file);
        if !is_file(&path)? {
            continue;
        }
        let text = fs::read_to_string(&path).with_context(|| unreadable(&path))?;
        let value: Value = serde_yaml_ng::from_str(&text).with_context(|| unreadable(&path))?;
        if value
            .get("dependencies")
            .and_then(Value::as_sequence)
            .is_some_and(|dependencies| !dependencies.is_empty())
        {
            return Ok(true);
        }
    }
    Ok(false)
}

fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to).with_context(|| unwritable(to))?;
    for entry in entries(from)? {
        let target = to.join(entry.file_name());
        if is_dir(&entry.path())? {
            copy_dir(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), &target).with_context(|| unwritable(&target))?;
        }
    }
    Ok(())
}
