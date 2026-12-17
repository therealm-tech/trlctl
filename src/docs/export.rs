use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::path::Path;

use anyhow::{Context, Result, bail};
use serde_yaml_ng::{Mapping, Value};
use tracing::{debug, warn};

use super::documentation::{document, place};
use super::model::{
    Catalog, CatalogApp, Cluster, ClusterEnv, DependencyGraph, Documentation, Edge, Env, Export,
    HistoryStep, Instance, Level, LevelDocumentation, LevelFile, ManifestObject, Platform, Repo,
    Repos, Resolved, SCHEMA_VERSION, Source,
};
use crate::SPEC_VERSION;
use crate::render::objects::from_yaml;
use crate::urls::without_credentials;
use crate::validate::config::{ConfigLevel, Loaded, Resolution, load, resolve};
use crate::validate::dependencies::{self, Entry};
use crate::validate::manifests::{
    EXTRA_MANIFESTS, KUSTOMIZATION, deploys_extra_manifests, is_kustomize, yaml_files,
};
use crate::validate::source::KUSTOMIZATION_FILES;
use crate::validate::{
    Finding, Findings, LevelFiles, entries, is_file, level_files, relative, subdirectories,
    unreadable, validate,
};

/// The layout breaks the specification, so it has no model.
#[derive(Debug)]
pub struct InvalidLayout(pub Vec<Finding>);

impl fmt::Display for InvalidLayout {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "the layout breaks the specification ({} violations); run `trlctl validate`",
            self.0.len()
        )
    }
}

impl std::error::Error for InvalidLayout {}

/// Resolves the layout whose repo catalogue is at `catalog` and repo
/// platforms at `platforms` into its documentation model.
///
/// # Errors
///
/// [`InvalidLayout`], holding the errors, when `trlctl validate` would fail
/// on the catalogue and one of the repo platforms; an error when no repo
/// platform is given, when two repo platforms hold a cluster of the same
/// name, or when a file of the layout cannot be read.
pub fn export(catalog: &Path, platforms: &[impl AsRef<Path>]) -> Result<Export> {
    let platforms: Vec<&Path> = platforms.iter().map(AsRef::as_ref).collect();
    if platforms.is_empty() {
        bail!("no repo platform given");
    }
    let mut errors: Vec<Finding> = Vec::new();
    for platform in &platforms {
        for finding in validate(catalog, platform)?
            .into_iter()
            .filter(Finding::is_error)
        {
            let finding = located(finding, platform, platforms.len());
            if !errors.contains(&finding) {
                errors.push(finding);
            }
        }
    }
    if !errors.is_empty() {
        return Err(InvalidLayout(errors).into());
    }
    Walk { catalog, platforms }.export()
}

/// A finding on a file of the repo platform `platform`, its path prefixed
/// with the platform's layout root when there are several to tell apart.
fn located(mut finding: Finding, platform: &Path, count: usize) -> Finding {
    let in_platform = ["envs", "clusters"]
        .iter()
        .any(|dir| finding.file == *dir || finding.file.starts_with(&format!("{dir}/")));
    if count > 1 && in_platform {
        finding.file = platform.join(&finding.file).display().to_string();
    }
    finding
}

struct Walk<'a> {
    catalog: &'a Path,
    /// The layout roots of the repo platforms, by index.
    platforms: Vec<&'a Path>,
}

/// The level files read once and shared by every instance.
struct Levels {
    apps: BTreeMap<String, LevelFiles>,
    /// The env levels of each repo platform, by index, then env and app.
    envs: Vec<BTreeMap<String, BTreeMap<String, LevelFiles>>>,
}

/// One level of an instance: where its files are, and what they hold.
struct LevelDir<'a> {
    level: Level,
    root: &'a Path,
    /// The level's directory, relative to `root`.
    dir: String,
    files: &'a LevelFiles,
}

struct Pending {
    id: String,
    model: Instance,
    entries: Vec<Entry>,
}

/// A cluster as the walk finds it: its name, the repo platform holding it,
/// and its directory.
struct ClusterDir<'a> {
    name: &'a str,
    repository: usize,
    dir: &'a Path,
}

impl Walk<'_> {
    fn export(&self) -> Result<Export> {
        let shared = self
            .platforms
            .iter()
            .any(|platform| same_dir(self.catalog, platform));
        let mut levels = Levels {
            apps: catalogue_levels(self.catalog)?,
            envs: Vec::new(),
        };
        let mut root_docs = Vec::new();
        let mut env_docs: BTreeMap<String, Vec<Documentation>> = BTreeMap::new();
        for (repository, platform) in self.platforms.iter().enumerate() {
            root_docs.push(place(platform, Some(repository), platform)?);
            let mut envs = BTreeMap::new();
            for (env, env_dir) in subdirectories(&platform.join("envs"))? {
                env_docs.entry(env.clone()).or_default().push(place(
                    platform,
                    Some(repository),
                    &env_dir,
                )?);
                envs.insert(env, levels_of(&env_dir.join("apps"), platform)?);
            }
            levels.envs.push(envs);
        }
        let mut clusters = BTreeMap::new();
        let mut homes: BTreeMap<String, usize> = BTreeMap::new();
        let mut pending = Vec::new();
        for (repository, platform) in self.platforms.iter().enumerate() {
            for (name, dir) in subdirectories(&platform.join("clusters"))? {
                if let Some(other) = homes.insert(name.clone(), repository) {
                    bail!(
                        "two repo platforms hold a cluster named `{name}`: {} and {}",
                        self.platforms[other].display(),
                        platform.display()
                    );
                }
                let at = ClusterDir {
                    name: &name,
                    repository,
                    dir: &dir,
                };
                let cluster = self.cluster(&at, &levels, &mut pending)?;
                clusters.insert(name, cluster);
            }
        }
        let instances = finish(pending);
        Ok(Export {
            schema_version: SCHEMA_VERSION,
            spec_version: SPEC_VERSION.to_owned(),
            shared_layout_root: shared,
            catalog: Catalog {
                documentation: if shared {
                    None
                } else {
                    Some(place(self.catalog, None, self.catalog)?)
                },
                apps: self.catalog_apps(&levels, &instances)?,
            },
            platform: Platform {
                documentation: root_docs,
                envs: env_index(&instances, env_docs),
                clusters,
            },
            dependency_graph: graph(&instances),
            inventoried_clusters: None,
            instances,
        })
    }

    fn cluster(
        &self,
        at: &ClusterDir,
        levels: &Levels,
        pending: &mut Vec<Pending>,
    ) -> Result<Cluster> {
        let (name, repository) = (at.name, Some(at.repository));
        let platform = self.platforms[at.repository];
        let cluster_apps = levels_of(&at.dir.join("apps"), platform)?;
        let repos = repos(at.dir)?;
        let mut envs = BTreeMap::new();
        for (env, env_dir) in subdirectories(&at.dir.join("envs"))? {
            let mut in_env = Vec::new();
            for (app, app_dir) in subdirectories(&env_dir.join("apps"))? {
                for (instance, dir) in subdirectories(&app_dir)? {
                    if !is_file(&dir.join("app.yaml"))? {
                        continue;
                    }
                    let own = level_files(platform, &dir, &mut Findings::default())?;
                    let names = [name, env.as_str(), app.as_str(), instance.as_str()];
                    let dirs = self.level_dirs(at.repository, names, levels, &cluster_apps, &own);
                    in_env.push(self.instance(at.repository, names, &dirs, &repos)?);
                }
            }
            if in_env.is_empty() {
                continue;
            }
            resolve_dependencies(&mut in_env);
            let env_model = ClusterEnv {
                documentation: place(platform, repository, &env_dir)?,
                instances: in_env.iter().map(|p| p.id.clone()).collect(),
            };
            envs.insert(env, env_model);
            pending.extend(in_env);
        }
        Ok(Cluster {
            repository: at.repository,
            documentation: place(platform, repository, at.dir)?,
            bootstrap: document(platform, &at.dir.join("BOOTSTRAP.md"))?,
            repo: repos,
            envs,
            sbom: None,
        })
    }

    /// The levels of an instance that have a directory, least specific first.
    fn level_dirs<'a>(
        &'a self,
        repository: usize,
        [cluster, env, app, instance]: [&str; 4],
        levels: &'a Levels,
        cluster_apps: &'a BTreeMap<String, LevelFiles>,
        own: &'a LevelFiles,
    ) -> Vec<LevelDir<'a>> {
        let platform = self.platforms[repository];
        let level = |level, root, dir, files| LevelDir {
            level,
            root,
            dir,
            files,
        };
        [
            levels
                .apps
                .get(app)
                .map(|f| level(Level::Catalogue, self.catalog, format!("apps/{app}"), f)),
            levels.envs[repository]
                .get(env)
                .and_then(|l| l.get(app))
                .map(|f| {
                    let dir = format!("envs/{env}/apps/{app}");
                    level(Level::Env, platform, dir, f)
                }),
            cluster_apps.get(app).map(|f| {
                let dir = format!("clusters/{cluster}/apps/{app}");
                level(Level::ClusterApp, platform, dir, f)
            }),
            Some(level(
                Level::Instance,
                platform,
                format!("clusters/{cluster}/envs/{env}/apps/{app}/{instance}"),
                own,
            )),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    fn catalog_apps(
        &self,
        levels: &Levels,
        instances: &BTreeMap<String, Instance>,
    ) -> Result<BTreeMap<String, CatalogApp>> {
        let mut apps = BTreeMap::new();
        for app in levels.apps.keys() {
            let ids = instances
                .iter()
                .filter(|(_, i)| &i.app == app)
                .map(|(id, _)| id.clone())
                .collect();
            let dir = self.catalog.join("apps").join(app);
            let extra = ExtraManifests::of(self.catalog, app)?;
            apps.insert(
                app.clone(),
                CatalogApp {
                    documentation: place(self.catalog, None, &dir)?,
                    extra_manifest_objects: manifest_objects(self.catalog, &extra.files)?,
                    extra_manifests: extra.files,
                    extra_manifests_kustomization: extra.kustomization,
                    instances: ids,
                },
            );
        }
        Ok(apps)
    }

    fn instance(
        &self,
        repository: usize,
        [cluster, env, app, instance]: [&str; 4],
        dirs: &[LevelDir],
        repos: &Repos,
    ) -> Result<Pending> {
        let file = |dir: &LevelDir, name: &str| format!("{}/{name}", dir.dir);
        let app_files: Vec<(String, Level, &ConfigLevel)> = dirs
            .iter()
            .map(|d| (file(d, "app.yaml"), d.level, &d.files.app))
            .collect();
        let argocd_files: Vec<(String, Level, &ConfigLevel)> = dirs
            .iter()
            .map(|d| (file(d, "argocd.yaml"), d.level, &d.files.argocd))
            .collect();
        let config = resolve(app_files.iter().map(|(f, v, l)| (f.as_str(), *v, *l)));
        let argocd = resolve(argocd_files.iter().map(|(f, v, l)| (f.as_str(), *v, *l)));
        let source = source(self.catalog, app, &config.effective, repos)?;
        let mut values_files = Vec::new();
        let mut values_levels = Vec::new();
        if source.kind.as_deref() == Some("helm") {
            for dir in dirs {
                let path = dir.root.join(&dir.dir).join("values.yaml");
                if is_file(&path)? {
                    values_levels.push((file(dir, "values.yaml"), dir.level, values_level(&path)?));
                    values_files.push(LevelFile {
                        level: dir.level,
                        path: file(dir, "values.yaml"),
                    });
                }
            }
        }
        let values = resolve(values_levels.iter().map(|(f, v, l)| (f.as_str(), *v, l)));
        let platform = self.platforms[repository];
        let mut documentation = Vec::new();
        for level in [
            Level::Catalogue,
            Level::Env,
            Level::ClusterApp,
            Level::Instance,
        ] {
            let (root, holder, dir) = match level {
                Level::Catalogue => (self.catalog, None, format!("apps/{app}")),
                Level::Env => (platform, Some(repository), format!("envs/{env}/apps/{app}")),
                Level::ClusterApp => (
                    platform,
                    Some(repository),
                    format!("clusters/{cluster}/apps/{app}"),
                ),
                Level::Instance => (
                    platform,
                    Some(repository),
                    format!("clusters/{cluster}/envs/{env}/apps/{app}/{instance}"),
                ),
            };
            documentation.push(LevelDocumentation {
                level,
                documentation: place(root, holder, &root.join(dir))?,
            });
        }
        let instance_dir = format!("clusters/{cluster}/envs/{env}/apps/{app}/{instance}");
        let manifests = yaml_files(platform, &platform.join(&instance_dir).join("manifests"))?;
        let extra = if deploys_extra_manifests(&config.effective) {
            ExtraManifests::of(self.catalog, app)?
        } else {
            ExtraManifests::default()
        };
        let extra_manifest_objects = manifest_objects(self.catalog, &extra.files)?;
        let manifest_objects = manifest_objects(platform, &manifests)?;
        let id = format!("{cluster}/{env}/{app}/{instance}");
        debug!(%id, "instance resolved");
        Ok(Pending {
            id,
            entries: dependencies::entries(&config.effective),
            model: Instance {
                cluster: cluster.to_owned(),
                env: env.to_owned(),
                app: app.to_owned(),
                instance: instance.to_owned(),
                source,
                config: resolved(config)?,
                bindings: BTreeMap::from([("argocd".to_owned(), resolved(argocd)?)]),
                values_files,
                values: resolved(values)?,
                extra_manifests: extra.files,
                extra_manifest_objects,
                extra_manifests_kustomization: extra.kustomization,
                manifests,
                manifest_objects,
                documentation,
                dependencies: Vec::new(),
                dependents: Vec::new(),
                sbom: None,
            },
        })
    }
}

/// An app's `extra-manifests/`: its `.yaml` files when they are plain
/// manifests, its kustomization file when it is Kustomize (layout
/// specification §6.8). Paths are relative to the catalogue.
#[derive(Default)]
struct ExtraManifests {
    files: Vec<String>,
    kustomization: Option<String>,
}

impl ExtraManifests {
    fn of(catalog: &Path, app: &str) -> Result<Self> {
        let dir = catalog.join("apps").join(app).join(EXTRA_MANIFESTS);
        Ok(if is_kustomize(&dir)? {
            Self {
                files: Vec::new(),
                kustomization: Some(relative(catalog, &dir.join(KUSTOMIZATION))),
            }
        } else {
            Self {
                files: yaml_files(catalog, &dir)?,
                kustomization: None,
            }
        })
    }
}

/// The level files of the catalogue's apps: the directories holding an
/// `app.yaml` (layout specification §6.1).
fn catalogue_levels(catalog: &Path) -> Result<BTreeMap<String, LevelFiles>> {
    let mut levels = BTreeMap::new();
    for (name, dir) in subdirectories(&catalog.join("apps"))? {
        if is_file(&dir.join("app.yaml"))? {
            levels.insert(name, level_files(catalog, &dir, &mut Findings::default())?);
        }
    }
    Ok(levels)
}

/// The level files of every directory under `dir`.
fn levels_of(dir: &Path, root: &Path) -> Result<BTreeMap<String, LevelFiles>> {
    let mut levels = BTreeMap::new();
    for (name, level_dir) in subdirectories(dir)? {
        levels.insert(
            name,
            level_files(root, &level_dir, &mut Findings::default())?,
        );
    }
    Ok(levels)
}

/// The envs that have instances, each with the ids of its instances on every
/// cluster.
fn env_index(
    instances: &BTreeMap<String, Instance>,
    mut docs: BTreeMap<String, Vec<Documentation>>,
) -> BTreeMap<String, Env> {
    let mut ids: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (id, instance) in instances {
        ids.entry(instance.env.clone())
            .or_default()
            .push(id.clone());
    }
    ids.into_iter()
        .map(|(env, instances)| {
            let documentation = docs.remove(&env).unwrap_or_default();
            (
                env,
                Env {
                    documentation,
                    instances,
                },
            )
        })
        .collect()
}

fn resolved(resolution: Resolution<Level>) -> Result<Resolved> {
    let provenance = resolution.provenance();
    let mut history = BTreeMap::new();
    for (pointer, steps) in resolution.history {
        let steps = steps
            .into_iter()
            .map(|step| {
                Ok(HistoryStep {
                    file: step.file,
                    level: step.level,
                    value: serde_json::to_value(step.value)?,
                })
            })
            .collect::<Result<_>>()?;
        history.insert(pointer, steps);
    }
    Ok(Resolved {
        effective: serde_json::to_value(Value::Mapping(resolution.effective))?,
        provenance,
        history,
    })
}

/// Whether `a` and `b` name one directory: for the repo catalogue and a repo
/// platform, one layout root holding both roles (layout specification §4).
fn same_dir(a: &Path, b: &Path) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

fn repos(cluster_dir: &Path) -> Result<Repos> {
    let value = match load(&cluster_dir.join("cluster.yaml"))? {
        Loaded::Value(value) => value,
        Loaded::Missing | Loaded::Unparsable(_) => Value::Null,
    };
    let role = |name: &str| {
        let field = |key: &str| {
            value
                .get("repo")
                .and_then(|repo| repo.get(name))
                .and_then(|role| role.get(key))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        Repo {
            url: without_credentials(&field("url")),
            revision: field("revision"),
            path: field("path"),
        }
    };
    Ok(Repos {
        catalog: role("catalog"),
        platform: role("platform"),
    })
}

fn source(catalog: &Path, app: &str, config: &Mapping, repos: &Repos) -> Result<Source> {
    let text = |key: &str| {
        config
            .get(key)
            .and_then(Value::as_str)
            .map(ToOwned::to_owned)
    };
    let (chart, path, url, revision) = (text("chart"), text("path"), text("url"), text("revision"));
    if chart.is_some() {
        return Ok(Source {
            kind: Some("helm".to_owned()),
            repository: without_credentials(&url.unwrap_or_default()),
            chart,
            path: None,
            revision: revision.unwrap_or_default(),
            held_by_catalog: false,
        });
    }
    if let Some(url) = url {
        return Ok(Source {
            kind: None,
            repository: without_credentials(&url),
            chart: None,
            path,
            revision: revision.unwrap_or_default(),
            held_by_catalog: false,
        });
    }
    let path = path.unwrap_or_default();
    Ok(Source {
        kind: Some(catalogue_kind(catalog, app, &path)?.to_owned()),
        repository: repos.catalog.url.clone(),
        chart: None,
        path: Some(path),
        revision: repos.catalog.revision.clone(),
        held_by_catalog: true,
    })
}

/// Layout specification §8.3, for a source held by the repo catalogue.
fn catalogue_kind(catalog: &Path, app: &str, path: &str) -> Result<&'static str> {
    if path.starts_with(&format!("apps/{app}/charts/")) {
        return Ok("helm");
    }
    if path == format!("apps/{app}/jsonnet") {
        return Ok("jsonnet");
    }
    kind_by_content(&catalog.join(path))
}

/// Layout specification §8.3, for a source that is Kustomize, Jsonnet or
/// plain manifests by the content of `dir`.
pub(crate) fn kind_by_content(dir: &Path) -> Result<&'static str> {
    let mut jsonnet = false;
    for entry in entries(dir)? {
        let name = entry.file_name();
        if KUSTOMIZATION_FILES.iter().any(|k| name == *k) {
            return Ok("kustomize");
        }
        jsonnet |= Path::new(&name)
            .extension()
            .is_some_and(|ext| ext == "jsonnet");
    }
    Ok(if jsonnet { "jsonnet" } else { "manifests" })
}

/// A Helm values file as a level of the merge. Helm merges values files the
/// way the level files merge: mappings key by key, a list or a scalar
/// replaced whole, a null removing the key.
fn values_level(path: &Path) -> Result<ConfigLevel> {
    Ok(match load(path)? {
        Loaded::Value(Value::Mapping(mapping)) => ConfigLevel::Override(mapping),
        Loaded::Value(Value::Null) | Loaded::Missing => ConfigLevel::nothing(),
        Loaded::Value(_) | Loaded::Unparsable(_) => {
            warn!(path = %path.display(), "values file is not a mapping, its values are left out");
            ConfigLevel::nothing()
        }
    })
}

/// The Kubernetes objects the manifests `files` of `root` declare.
fn manifest_objects(root: &Path, files: &[String]) -> Result<Vec<ManifestObject>> {
    let mut objects = Vec::new();
    for file in files {
        let path = root.join(file);
        let text = fs::read_to_string(&path).with_context(|| unreadable(&path))?;
        match from_yaml(&text, file) {
            Ok(found) => objects.extend(found.into_iter().map(|object| ManifestObject {
                file: file.clone(),
                kind: object.kind,
                name: object.name,
            })),
            Err(error) => warn!(%file, "{error:#}, its objects are left out"),
        }
    }
    Ok(objects)
}

/// Fills `dependencies` for the instances of one env on one cluster
/// (layout specification §8.5).
fn resolve_dependencies(in_env: &mut [Pending]) {
    let existing: BTreeSet<(String, String)> = in_env
        .iter()
        .map(|p| (p.model.app.clone(), p.model.instance.clone()))
        .collect();
    let prefix = |p: &Pending| format!("{}/{}", p.model.cluster, p.model.env);
    for pending in in_env.iter_mut() {
        let prefix = prefix(pending);
        let mut targets: Vec<String> = pending
            .entries
            .iter()
            .flat_map(|entry| dependencies::designated(&existing, entry))
            .map(|(app, instance)| format!("{prefix}/{app}/{instance}"))
            .collect();
        targets.sort();
        targets.dedup();
        pending.model.dependencies = targets;
    }
}

/// The instances by id, with their dependents filled from the dependencies.
fn finish(pending: Vec<Pending>) -> BTreeMap<String, Instance> {
    let mut instances: BTreeMap<String, Instance> =
        pending.into_iter().map(|p| (p.id, p.model)).collect();
    let edges: Vec<(String, String)> = instances
        .iter()
        .flat_map(|(id, i)| {
            i.dependencies
                .iter()
                .map(move |to| (id.clone(), to.clone()))
        })
        .collect();
    for (from, to) in edges {
        if let Some(target) = instances.get_mut(&to) {
            target.dependents.push(from);
        }
    }
    for instance in instances.values_mut() {
        instance.dependents.sort();
    }
    instances
}

fn graph(instances: &BTreeMap<String, Instance>) -> DependencyGraph {
    DependencyGraph {
        nodes: instances.keys().cloned().collect(),
        edges: instances
            .iter()
            .flat_map(|(id, i)| {
                i.dependencies.iter().map(move |to| Edge {
                    from: id.clone(),
                    to: to.clone(),
                })
            })
            .collect(),
    }
}
