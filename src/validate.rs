pub(crate) mod argocd;
pub(crate) mod config;
pub(crate) mod dependencies;
pub(crate) mod extra_manifests;
pub(crate) mod manifests;
pub(crate) mod source;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::Serialize;
use serde_yaml_ng::{Mapping, Value};
use tracing::debug;

use crate::git;
use crate::names::is_valid_name;
use crate::sbom::declared;
use crate::urls::{
    is_chart_repository_url, is_git_url, same_repository, to_https, without_credentials,
};
use argocd::ARGOCD;
use config::{
    APP, ConfigLevel, Document, History, Loaded, STRING_FIELDS, check_non_empty_strings,
    cluster_repos, config_level, effective, is_set, load, pointer_token, resolve,
};
use dependencies::{Declared, Instance};
use manifests::EXTRA_MANIFESTS;
use source::check_catalogue_source;

/// The files of a level, warned about where no level reads them.
const LEVEL_FILE_NAMES: [&str; 3] = [APP.file_name, "values.yaml", ARGOCD.file_name];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    /// The layout breaks the specification.
    Error,
    /// The layout follows the specification, but something about it is
    /// likely wrong or will fail once Argo CD renders it.
    Warning,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Finding {
    /// The file or directory at fault, relative to its layout root.
    pub file: String,
    pub severity: Severity,
    /// The section of the specification it relates to, e.g. `§8.2`; `None`
    /// for a warning the specification says nothing about.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub section: Option<String>,
    pub message: String,
}

impl Finding {
    #[must_use]
    pub fn is_error(&self) -> bool {
        self.severity == Severity::Error
    }
}

#[derive(Default)]
pub(crate) struct Findings(BTreeSet<Finding>);

impl Findings {
    fn push(&mut self, file: &str, section: &str, message: impl Into<String>) {
        self.insert(file, Severity::Error, Some(section), message.into());
    }

    fn warn(&mut self, file: &str, section: Option<&str>, message: impl Into<String>) {
        self.insert(file, Severity::Warning, section, message.into());
    }

    fn insert(&mut self, file: &str, severity: Severity, section: Option<&str>, message: String) {
        let finding = Finding {
            file: file.to_owned(),
            severity,
            section: section.map(str::to_owned),
            message,
        };
        debug!(file = %finding.file, severity = ?finding.severity, section = ?finding.section, message = %finding.message, "finding");
        self.0.insert(finding);
    }
}

/// Validates the repo catalogue whose layout root is `catalog` and the repo
/// platform whose layout root is `platform` against the layout specification.
///
/// # Errors
///
/// When a directory or file of either layout cannot be read.
pub fn validate(catalog: &Path, platform: &Path) -> Result<Vec<Finding>> {
    let mut out = Findings::default();
    let apps = load_catalogue(catalog, &mut out)?;
    let envs = load_envs(platform, &apps, &mut out)?;
    check_clusters(catalog, platform, &apps, &envs, &mut out)?;
    Ok(out.0.into_iter().collect())
}

/// What the directory of one level holds. The two combine across levels
/// independently of each other (layout specification §10.5).
pub(crate) struct LevelFiles {
    pub app: ConfigLevel,
    pub argocd: ConfigLevel,
}

pub(crate) fn level_files(root: &Path, dir: &Path, out: &mut Findings) -> Result<LevelFiles> {
    Ok(LevelFiles {
        app: config_file(root, dir, &APP, out)?,
        argocd: config_file(root, dir, &ARGOCD, out)?,
    })
}

fn load_catalogue(catalog: &Path, out: &mut Findings) -> Result<BTreeMap<String, LevelFiles>> {
    let mut apps = BTreeMap::new();
    let apps_dir = catalog.join("apps");
    if !is_dir(&apps_dir)? {
        out.push("apps/", "§4", "the repo catalogue has no `apps/` directory");
        return Ok(apps);
    }
    for (name, dir) in subdirectories(&apps_dir)? {
        let path = dir.join("app.yaml");
        if !is_file(&path)? {
            debug!(dir = %dir.display(), "not an app: no app.yaml");
            continue;
        }
        let file = relative(catalog, &path);
        check_name(&name, &format!("apps/{name}/"), out);
        let files = level_files(catalog, &dir, out)?;
        let extra = dir.join(EXTRA_MANIFESTS);
        if manifests::is_kustomize(&extra)? {
            extra_manifests::check(catalog, &extra, out)?;
        } else {
            manifests::check_directory(
                catalog,
                &extra,
                "§6.8",
                "an app's `extra-manifests/`",
                out,
            )?;
        }
        let own = effective([&files.app]);
        let sources = ["chart", "path"].iter().filter(|f| is_set(&own, f)).count();
        if sources != 1 {
            out.push(
                &file,
                "§6.2",
                "the catalogue `app.yaml` must set exactly one of `chart` and `path`",
            );
        }
        apps.insert(name, files);
    }
    debug!(count = apps.len(), "catalogue loaded");
    Ok(apps)
}

fn load_envs(
    platform: &Path,
    apps: &BTreeMap<String, LevelFiles>,
    out: &mut Findings,
) -> Result<BTreeMap<(String, String), LevelFiles>> {
    let mut envs = BTreeMap::new();
    for (env, env_dir) in subdirectories(&platform.join("envs"))? {
        check_name(&env, &format!("envs/{env}/"), out);
        check_unread_env_levels(&env, &env_dir, apps, out)?;
        for (app, dir) in subdirectories(&env_dir.join("apps"))? {
            check_name(&app, &format!("envs/{env}/apps/{app}/"), out);
            envs.insert((env.clone(), app), level_files(platform, &dir, out)?);
        }
    }
    Ok(envs)
}

/// Layout specification §5: an env level sits under `envs/<env>/apps/`. One
/// directly under `envs/<env>/` is ignored, so its overrides silently go missing.
fn check_unread_env_levels(
    env: &str,
    env_dir: &Path,
    apps: &BTreeMap<String, LevelFiles>,
    out: &mut Findings,
) -> Result<()> {
    for (name, dir) in subdirectories(env_dir)? {
        if name != "apps" && apps.contains_key(&name) && has_level_file(&dir)? {
            out.warn(
                &format!("envs/{env}/{name}/"),
                Some("§5"),
                format!(
                    "not read: the env level of `{name}` lives under `envs/{env}/apps/{name}/`"
                ),
            );
        }
    }
    Ok(())
}

fn check_clusters(
    catalog: &Path,
    platform: &Path,
    apps: &BTreeMap<String, LevelFiles>,
    envs: &BTreeMap<(String, String), LevelFiles>,
    out: &mut Findings,
) -> Result<()> {
    let clusters_dir = platform.join("clusters");
    if !is_dir(&clusters_dir)? {
        out.push(
            "clusters/",
            "§4",
            "the repo platform has no `clusters/` directory",
        );
        return Ok(());
    }
    for (cluster, cluster_dir) in subdirectories(&clusters_dir)? {
        check_name(&cluster, &format!("clusters/{cluster}/"), out);
        check_cluster_file(platform, &cluster_dir, out)?;
        check_unread_directories(&cluster, &cluster_dir, apps, out)?;
        let mut cluster_apps = BTreeMap::new();
        for (app, dir) in subdirectories(&cluster_dir.join("apps"))? {
            check_name(&app, &format!("clusters/{cluster}/apps/{app}/"), out);
            cluster_apps.insert(app, level_files(platform, &dir, out)?);
        }
        for (env, env_dir) in subdirectories(&cluster_dir.join("envs"))? {
            let level = Levels {
                catalog,
                platform,
                apps,
                envs,
                cluster_apps: &cluster_apps,
                cluster: &cluster,
                env: &env,
            };
            check_env(&level, &env_dir, out)?;
        }
    }
    Ok(())
}

/// Layout specification §5: only `apps/` and `envs/` are read under `clusters/<cluster>/`.
/// Any other directory is ignored, but one holding instances or a
/// cluster×app file is almost certainly misplaced, so it gets a warning.
fn check_unread_directories(
    cluster: &str,
    cluster_dir: &Path,
    apps: &BTreeMap<String, LevelFiles>,
    out: &mut Findings,
) -> Result<()> {
    for (name, dir) in subdirectories(cluster_dir)? {
        if name == "apps" || name == "envs" {
            continue;
        }
        let file = format!("clusters/{cluster}/{name}/");
        if has_instances(&dir)? || has_instances(&dir.join("apps"))? {
            out.warn(
                &file,
                Some("§5"),
                format!(
                    "not read, so the instances under it are not deployed: \
                     the instances of the env `{name}` live under `clusters/{cluster}/envs/{name}/apps/`"
                ),
            );
        } else if apps.contains_key(&name) && has_level_file(&dir)? {
            out.warn(
                &file,
                Some("§5"),
                format!(
                    "not read: the cluster×app level of `{name}` lives under `clusters/{cluster}/apps/{name}/`"
                ),
            );
        }
    }
    Ok(())
}

fn check_cluster_file(platform: &Path, cluster_dir: &Path, out: &mut Findings) -> Result<()> {
    let path = cluster_dir.join("cluster.yaml");
    let file = relative(platform, &path);
    let value = match load(&path)? {
        Loaded::Missing => {
            out.push(
                &file,
                "§7.4",
                "every cluster directory must hold a `cluster.yaml`",
            );
            return Ok(());
        }
        Loaded::Unparsable(error) => {
            out.push(&file, "§9", format!("unparsable YAML: {error}"));
            return Ok(());
        }
        Loaded::Value(value) => value,
    };
    if let Some(repos) = cluster_repos(&value, &file, out) {
        check_platform_repository(
            platform,
            &repos.platform_url,
            &repos.platform_path,
            &file,
            out,
        );
    }
    Ok(())
}

/// Layout specification §9: `repo.platform` designates the repository and layout root
/// holding the `cluster.yaml`. Checkable only when `platform` is in a Git
/// checkout, and the URL only when that checkout has an `origin` remote. A
/// URL mismatch is only a warning: a fork or a mirror has another `origin`.
fn check_platform_repository(
    platform: &Path,
    url: &str,
    path: &str,
    file: &str,
    out: &mut Findings,
) {
    let Some(toplevel) = git::toplevel(platform) else {
        debug!(platform = %platform.display(), "not a Git checkout: repo.platform not compared");
        return;
    };
    if let Some(origin) = git::origin_url(platform)
        && !same_repository(&origin, url)
    {
        let origin = to_https(&origin).unwrap_or_else(|| without_credentials(&origin));
        let url = without_credentials(url);
        out.warn(
            file,
            Some("§9"),
            format!(
                "`repo.platform.url` `{url}` does not designate the `origin` of this checkout (`{origin}`); \
                 expected when validating a fork or a mirror"
            ),
        );
    }
    let (Ok(toplevel), Ok(root)) = (fs::canonicalize(toplevel), fs::canonicalize(platform)) else {
        return;
    };
    let Ok(layout_root) = root.strip_prefix(&toplevel) else {
        return;
    };
    let layout_root = layout_root.to_string_lossy();
    let declared = path.trim_matches('/');
    if declared != layout_root {
        out.push(
            file,
            "§9",
            format!(
                "`repo.platform.path` `{declared}` does not designate the layout root holding this file (`{layout_root}`)"
            ),
        );
    }
}

struct Levels<'a> {
    catalog: &'a Path,
    platform: &'a Path,
    apps: &'a BTreeMap<String, LevelFiles>,
    envs: &'a BTreeMap<(String, String), LevelFiles>,
    cluster_apps: &'a BTreeMap<String, LevelFiles>,
    cluster: &'a str,
    env: &'a str,
}

fn check_env(level: &Levels, env_dir: &Path, out: &mut Findings) -> Result<()> {
    let (cluster, env) = (level.cluster, level.env);
    check_instances_outside_apps(level, env_dir, out)?;
    let mut existing: BTreeSet<Instance> = BTreeSet::new();
    let mut declared = Vec::new();
    for (app, app_dir) in subdirectories(&env_dir.join("apps"))? {
        check_intermediate_files(level, &app, &app_dir, &format!("apps/{app}"), out)?;
        for (instance, dir) in subdirectories(&app_dir)? {
            let path = dir.join("app.yaml");
            if !is_file(&path)? {
                debug!(dir = %dir.display(), "not an instance: no app.yaml");
                continue;
            }
            check_name(env, &format!("clusters/{cluster}/envs/{env}/"), out);
            check_name(
                &app,
                &format!("clusters/{cluster}/envs/{env}/apps/{app}/"),
                out,
            );
            check_name(
                &instance,
                &format!("clusters/{cluster}/envs/{env}/apps/{app}/{instance}/"),
                out,
            );
            let file = relative(level.platform, &path);
            existing.insert((app.clone(), instance.clone()));
            let own = level_files(level.platform, &dir, out)?;
            manifests::check_directory(
                level.platform,
                &dir.join("manifests"),
                "§7.3",
                "an instance's `manifests/`",
                out,
            )?;
            let Some(catalogue) = level.apps.get(&app) else {
                out.push(
                    &file,
                    "§7.3",
                    format!("`{app}` is not an app of the repo catalogue"),
                );
                continue;
            };
            let levels = [
                Some((format!("apps/{app}/app.yaml"), catalogue)),
                level
                    .envs
                    .get(&(env.to_owned(), app.clone()))
                    .map(|l| (format!("envs/{env}/apps/{app}/app.yaml"), l)),
                level
                    .cluster_apps
                    .get(&app)
                    .map(|l| (format!("clusters/{cluster}/apps/{app}/app.yaml"), l)),
                Some((file.clone(), &own)),
            ];
            let argocd = effective(levels.iter().flatten().map(|(_, l)| &l.argocd));
            argocd::check_effective(&argocd, &file, out);
            let resolution = resolve(levels.iter().enumerate().filter_map(|(rank, level)| {
                level
                    .as_ref()
                    .map(|(path, l)| (path.as_str(), rank, &l.app))
            }));
            check_sbom_drift(&resolution.effective, &resolution.history, &file, out);
            let levels: Vec<(String, &ConfigLevel)> = levels
                .into_iter()
                .flatten()
                .map(|(file, l)| (file, &l.app))
                .collect();
            dependencies::check_null_entries(&levels, out);
            let config = effective(levels.iter().map(|(_, l)| *l));
            check_effective(level.catalog, &app, &config, &file, out)?;
            let deployed = manifests::Instance {
                catalog: level.catalog,
                platform: level.platform,
                app: &app,
                dir: &dir,
                effective: &config,
            };
            manifests::check_conflicts(&deployed, out)?;
            declared.push(Declared {
                instance: (app.clone(), instance.clone()),
                entries: dependencies::entries(&config),
                file,
            });
        }
    }
    dependencies::check(cluster, env, &existing, &declared, out);
    Ok(())
}

/// Layout specification §5: only `apps/` is read under
/// `clusters/<cluster>/envs/<env>/`.
fn check_instances_outside_apps(level: &Levels, env_dir: &Path, out: &mut Findings) -> Result<()> {
    let (cluster, env) = (level.cluster, level.env);
    for (name, dir) in subdirectories(env_dir)? {
        if name == "apps" {
            continue;
        }
        if holds_instances(&dir)? {
            out.warn(
                &format!("clusters/{cluster}/envs/{env}/{name}/"),
                Some("§5"),
                format!(
                    "not read, so the instances under it are not deployed: the instances of \
                     `{name}` live under `clusters/{cluster}/envs/{env}/apps/{name}/`"
                ),
            );
        }
        if level.apps.contains_key(&name) {
            check_intermediate_files(level, &name, &dir, &name, out)?;
        }
    }
    Ok(())
}

/// `subpath` is `app_dir` relative to `clusters/<cluster>/envs/<env>/`.
fn check_intermediate_files(
    level: &Levels,
    app: &str,
    app_dir: &Path,
    subpath: &str,
    out: &mut Findings,
) -> Result<()> {
    let (cluster, env) = (level.cluster, level.env);
    for unread in LEVEL_FILE_NAMES {
        if is_file(&app_dir.join(unread))? {
            out.warn(
                &format!("clusters/{cluster}/envs/{env}/{subpath}/{unread}"),
                Some("§7.3"),
                format!(
                    "not read: no configuration level sits between the env and the instance; \
                     the env level of `{app}` is `envs/{env}/apps/{app}/{unread}`"
                ),
            );
        }
    }
    Ok(())
}

/// Warns about each `sbom` entry set at a less specific level than the
/// source: a level that changes the source and keeps the entries below it
/// inventories versions its source may not run. `rank` orders the levels.
fn check_sbom_drift(effective: &Mapping, history: &History<usize>, file: &str, out: &mut Findings) {
    let last = |pointer: &str| history.get(pointer).and_then(|steps| steps.last());
    let Some((field, source)) = ["chart", "url", "path", "revision"]
        .into_iter()
        .filter_map(|field| Some((field, last(&format!("/{field}"))?)))
        .max_by_key(|(_, step)| step.level)
    else {
        return;
    };
    let sbom = declared::Declared::read(effective).0;
    let images = sbom.images.keys().map(|name| {
        (
            format!("sbom.images.{name}"),
            format!("/sbom/images/{}", pointer_token(name)),
        )
    });
    let charts = sbom.charts.keys().map(|name| {
        (
            format!("sbom.charts.{name}"),
            format!("/sbom/charts/{}/version", pointer_token(name)),
        )
    });
    for (entry, pointer) in images.chain(charts) {
        if let Some(step) = last(&pointer)
            && step.level < source.level
        {
            out.warn(
                file,
                Some("§8.6"),
                format!(
                    "effective configuration: `{field}` is set by `{}`, `{entry}` by the less \
                     specific `{}`: check that the source still runs that version",
                    source.file, step.file
                ),
            );
        }
    }
}

fn check_effective(
    catalog: &Path,
    app: &str,
    effective: &Mapping,
    file: &str,
    out: &mut Findings,
) -> Result<()> {
    // §8.6 places no requirement: what `sbom` leaves unread is no violation.
    for reason in declared::Declared::read(effective).1 {
        out.warn(
            file,
            Some("§8.6"),
            format!("effective configuration: {reason}"),
        );
    }
    check_non_empty_strings(
        effective,
        &STRING_FIELDS,
        "effective configuration",
        "§8.1",
        file,
        out,
    );
    let text = |field: &str| effective.get(field).and_then(Value::as_str);
    let (chart, path, url, revision) = (
        is_set(effective, "chart"),
        is_set(effective, "path"),
        is_set(effective, "url"),
        is_set(effective, "revision"),
    );
    if chart == path {
        out.push(
            file,
            "§8.2",
            "effective configuration: exactly one of `chart` and `path` must be set",
        );
    }
    if chart {
        if !url || !revision {
            out.push(
                file,
                "§8.2",
                "effective configuration: `chart` requires `url` and `revision`",
            );
        }
        if let Some(url) = text("url")
            && !is_chart_repository_url(url)
        {
            out.push(
                file,
                "§8.2",
                format!(
                    "effective configuration: `url` `{}` must be a Helm chart repository (`https://…`) \
                     or an OCI registry written without a scheme",
                    without_credentials(url)
                ),
            );
        }
    } else if path && url {
        if let Some(url) = text("url")
            && !is_git_url(url)
        {
            out.push(
                file,
                "§8.2",
                format!(
                    "effective configuration: `url` `{}` must be a Git repository when `path` is set",
                    without_credentials(url)
                ),
            );
        }
        if !revision {
            out.push(
                file,
                "§8.2",
                "effective configuration: `path` with `url` requires `revision`",
            );
        }
    } else if path {
        if revision {
            out.push(
                file,
                "§8.2",
                "effective configuration: `revision` must not be set when `url` is not set",
            );
        }
        if let Some(path) = text("path") {
            check_catalogue_source(catalog, app, path, file, out)?;
        }
    }
    Ok(())
}

fn config_file(
    root: &Path,
    dir: &Path,
    document: &Document,
    out: &mut Findings,
) -> Result<ConfigLevel> {
    let path = dir.join(document.file_name);
    let file = relative(root, &path);
    Ok(match load(&path)? {
        Loaded::Missing => ConfigLevel::nothing(),
        Loaded::Unparsable(error) => {
            out.push(
                &file,
                document.root_section,
                format!("unparsable YAML: {error}"),
            );
            ConfigLevel::nothing()
        }
        Loaded::Value(value) => config_level(&value, document, &file, out),
    })
}

fn check_name(name: &str, file: &str, out: &mut Findings) {
    if !is_valid_name(name) {
        out.push(
            file,
            "§5",
            format!(
                "`{name}` is not a valid name: lowercase letters, digits and `-`, starting and ending \
                 with a letter or a digit, at most 63 characters"
            ),
        );
    }
}

fn has_level_file(dir: &Path) -> Result<bool> {
    for name in LEVEL_FILE_NAMES {
        if is_file(&dir.join(name))? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether `dir` holds `<app>/<instance>/app.yaml`.
fn has_instances(dir: &Path) -> Result<bool> {
    for (_, app_dir) in subdirectories(dir)? {
        if holds_instances(&app_dir)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether `app_dir` holds `<instance>/app.yaml`.
fn holds_instances(app_dir: &Path) -> Result<bool> {
    for (_, instance_dir) in subdirectories(app_dir)? {
        if is_file(&instance_dir.join("app.yaml"))? {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(crate) fn subdirectories(dir: &Path) -> Result<Vec<(String, PathBuf)>> {
    if !is_dir(dir)? {
        return Ok(Vec::new());
    }
    let mut dirs = Vec::new();
    for entry in entries(dir)? {
        let file_type = entry
            .file_type()
            .with_context(|| unreadable(&entry.path()))?;
        if file_type.is_dir() {
            dirs.push((
                entry.file_name().to_string_lossy().into_owned(),
                entry.path(),
            ));
        }
    }
    dirs.sort();
    Ok(dirs)
}

pub(crate) fn entries(dir: &Path) -> Result<Vec<fs::DirEntry>> {
    let context = || unreadable(dir);
    fs::read_dir(dir)
        .with_context(context)?
        .map(|entry| entry.with_context(context))
        .collect()
}

pub(crate) fn is_file(path: &Path) -> Result<bool> {
    Ok(metadata(path)?.is_some_and(|m| m.is_file()))
}

pub(crate) fn is_dir(path: &Path) -> Result<bool> {
    Ok(metadata(path)?.is_some_and(|m| m.is_dir()))
}

/// `Path::is_file` and `Path::is_dir` answer `false` when permission is
/// denied, which would skip an unreadable directory as if it were absent.
fn metadata(path: &Path) -> Result<Option<fs::Metadata>> {
    match fs::metadata(path) {
        Ok(metadata) => Ok(Some(metadata)),
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            Ok(None)
        }
        Err(error) => Err(error).with_context(|| unreadable(path)),
    }
}

pub(crate) fn unreadable(path: &Path) -> String {
    format!("cannot read {}", path.display())
}

pub(crate) fn relative(root: &Path, path: &Path) -> String {
    let relative = path.strip_prefix(root).unwrap_or(path);
    relative
        .components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}
