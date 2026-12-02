//! The binaries `render` runs as subprocesses: `helm`, `kustomize`, `jsonnet`
//! and `git`. Each reads its own configuration and credentials; trlctl passes
//! none.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use tracing::debug;

/// What `helm template` assumes of the cluster, which it cannot ask.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Capabilities {
    /// `.Capabilities.KubeVersion`; Helm's own default when `None`.
    pub kube_version: Option<String>,
    /// Added to `.Capabilities.APIVersions`.
    pub api_versions: Vec<String>,
}

/// Where `helm pull` finds a chart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChartSource {
    /// A Helm chart repository by URL, which Helm reaches anonymously.
    Url(String),
    /// An entry of Helm's repository configuration by name, which Helm
    /// reaches with the entry's credentials and TLS settings.
    Entry(String),
    /// An OCI registry and path, without a scheme.
    Oci(String),
}

/// An entry of Helm's repository configuration, as `helm repo list` shows it:
/// without its credentials.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct HelmRepository {
    pub name: String,
    pub url: String,
}

#[cfg_attr(test, mockall::automock)]
pub trait Tools {
    /// The output of `helm template` for `chart`, a chart directory, with the
    /// `values` files in order.
    ///
    /// # Errors
    ///
    /// When `helm` cannot be run or fails.
    fn helm_template(
        &self,
        release: &str,
        chart: &Path,
        namespace: &str,
        values: &[PathBuf],
        capabilities: &Capabilities,
    ) -> Result<String>;

    /// The entries of Helm's repository configuration.
    ///
    /// # Errors
    ///
    /// When `helm` cannot be run, fails or prints something else than a JSON
    /// list of entries.
    fn helm_repositories(&self) -> Result<Vec<HelmRepository>>;

    /// Downloads the index of the entry `name` of Helm's repository
    /// configuration into Helm's repository cache.
    ///
    /// # Errors
    ///
    /// When `helm` cannot be run or fails.
    fn helm_repo_update(&self, name: &str) -> Result<()>;

    /// Pulls `chart` at `version` from `source` and untars it into
    /// `destination`.
    ///
    /// # Errors
    ///
    /// When `helm` cannot be run or fails.
    fn helm_pull(
        &self,
        source: &ChartSource,
        chart: &str,
        version: &str,
        destination: &Path,
    ) -> Result<()>;

    /// Fetches the dependencies the `Chart.yaml` of `chart` lists into its
    /// `charts/`.
    ///
    /// # Errors
    ///
    /// When `helm` cannot be run or fails.
    fn helm_dependency_build(&self, chart: &Path) -> Result<()>;

    /// The output of `kustomize build` for `dir`.
    ///
    /// # Errors
    ///
    /// When `kustomize` cannot be run or fails.
    fn kustomize_build(&self, dir: &Path) -> Result<String>;

    /// The JSON `file` evaluates to, with `library_paths` searched after the
    /// importing file's directory, the last one first.
    ///
    /// # Errors
    ///
    /// When `jsonnet` cannot be run or fails.
    fn jsonnet(&self, file: &Path, library_paths: &[PathBuf]) -> Result<String>;

    /// Fetches `revision` of `url` into the bare repository `repository`,
    /// created when missing, and returns its commit.
    ///
    /// # Errors
    ///
    /// When `git` cannot be run or fails.
    fn git_fetch(&self, repository: &Path, url: &str, revision: &str) -> Result<String>;

    /// Writes the files of `commit`, from the bare repository `repository`,
    /// into `destination`.
    ///
    /// # Errors
    ///
    /// When `git` cannot be run or fails.
    fn git_checkout(&self, repository: &Path, commit: &str, destination: &Path) -> Result<()>;
}

/// The binaries found on the `PATH`.
pub struct Binaries;

impl Tools for Binaries {
    fn helm_template(
        &self,
        release: &str,
        chart: &Path,
        namespace: &str,
        values: &[PathBuf],
        capabilities: &Capabilities,
    ) -> Result<String> {
        let mut args: Vec<OsString> = vec![
            "template".into(),
            release.into(),
            chart.into(),
            "--namespace".into(),
            namespace.into(),
            "--include-crds".into(),
        ];
        if let Some(version) = &capabilities.kube_version {
            args.extend(["--kube-version".into(), version.into()]);
        }
        for api_version in &capabilities.api_versions {
            args.extend(["--api-versions".into(), api_version.into()]);
        }
        for file in values {
            args.extend(["--values".into(), file.into()]);
        }
        run("helm", &args, None)
    }

    fn helm_repositories(&self) -> Result<Vec<HelmRepository>> {
        let output = run(
            "helm",
            &[
                "repo".into(),
                "list".into(),
                "--output".into(),
                "json".into(),
            ],
            None,
        )?;
        serde_json::from_str(&output).context("`helm repo list` printed no list of repositories")
    }

    fn helm_repo_update(&self, name: &str) -> Result<()> {
        run("helm", &["repo".into(), "update".into(), name.into()], None).map(drop)
    }

    fn helm_pull(
        &self,
        source: &ChartSource,
        chart: &str,
        version: &str,
        destination: &Path,
    ) -> Result<()> {
        run(
            "helm",
            &pull_args(source, chart, version, destination),
            None,
        )
        .map(drop)
    }

    fn helm_dependency_build(&self, chart: &Path) -> Result<()> {
        run(
            "helm",
            &["dependency".into(), "build".into(), chart.into()],
            None,
        )
        .map(drop)
    }

    fn kustomize_build(&self, dir: &Path) -> Result<String> {
        run("kustomize", &["build".into(), dir.into()], None)
    }

    fn jsonnet(&self, file: &Path, library_paths: &[PathBuf]) -> Result<String> {
        let mut args: Vec<OsString> = Vec::new();
        for dir in library_paths {
            args.extend(["--jpath".into(), dir.into()]);
        }
        args.push(file.into());
        run("jsonnet", &args, None)
    }

    fn git_fetch(&self, repository: &Path, url: &str, revision: &str) -> Result<String> {
        run(
            "git",
            &[
                "init".into(),
                "--quiet".into(),
                "--bare".into(),
                repository.into(),
            ],
            None,
        )?;
        let git_dir: OsString = repository.into();
        // A ref of this run's own, rather than the shared `FETCH_HEAD`, which
        // another run fetching into the same cache may overwrite before it
        // is read.
        let reference = format!(
            "refs/trlctl/{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        );
        let git = |args: &[&str]| {
            let mut all: Vec<OsString> = vec!["--git-dir".into(), git_dir.clone()];
            all.extend(args.iter().map(OsString::from));
            run("git", &all, None)
        };
        git(&[
            "fetch",
            "--quiet",
            "--depth",
            "1",
            "--no-tags",
            url,
            &format!("+{revision}:{reference}"),
        ])?;
        let commit = git(&["rev-parse", "--verify", &format!("{reference}^{{commit}}")]);
        git(&["update-ref", "-d", &reference])?;
        Ok(commit?.trim().to_owned())
    }

    fn git_checkout(&self, repository: &Path, commit: &str, destination: &Path) -> Result<()> {
        std::fs::create_dir_all(destination)
            .with_context(|| crate::output::unwritable(destination))?;
        // The bare repository's own index is shared by every checkout of the
        // cache; one beside the destination keeps two runs from mixing theirs.
        let index = destination.with_extension("index");
        run(
            "git",
            &[
                "--git-dir".into(),
                repository.into(),
                "--work-tree".into(),
                destination.into(),
                "checkout".into(),
                "--quiet".into(),
                "--force".into(),
                commit.into(),
                "--".into(),
                ".".into(),
            ],
            Some(("GIT_INDEX_FILE", &index)),
        )
        .map(drop)
    }
}

fn pull_args(
    source: &ChartSource,
    chart: &str,
    version: &str,
    destination: &Path,
) -> Vec<OsString> {
    let mut args: Vec<OsString> = vec!["pull".into()];
    match source {
        ChartSource::Url(url) => args.extend([chart.into(), "--repo".into(), url.into()]),
        ChartSource::Entry(name) => args.push(format!("{name}/{chart}").into()),
        ChartSource::Oci(registry) => {
            args.push(format!("oci://{}/{chart}", registry.trim_end_matches('/')).into());
        }
    }
    args.extend([
        "--version".into(),
        version.into(),
        "--untar".into(),
        "--destination".into(),
        destination.into(),
    ]);
    args
}

/// Runs `program` and returns its stdout; its stderr becomes the error when it
/// fails. The arguments hold no credentials: URLs reach this point without
/// them.
fn run(program: &str, args: &[OsString], env: Option<(&str, &Path)>) -> Result<String> {
    let line = std::iter::once(program.to_owned())
        .chain(args.iter().map(|arg| arg.to_string_lossy().into_owned()))
        .collect::<Vec<_>>()
        .join(" ");
    debug!(command = %line, "running");
    let mut command = Command::new(program);
    command.args(args);
    if let Some((name, value)) = env {
        command.env(name, value);
    }
    let output = command
        .output()
        .with_context(|| format!("cannot run `{program}`: is it installed and on the PATH?"))?;
    if !output.status.success() {
        bail!(
            "`{line}` failed with {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    String::from_utf8(output.stdout).with_context(|| format!("`{line}` printed invalid UTF-8"))
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::path::Path;

    use super::{ChartSource, pull_args};

    fn pull(source: &ChartSource) -> Vec<OsString> {
        pull_args(source, "argo-cd", "10.11.6", Path::new("/tmp/pulled"))
    }

    fn line(args: &[OsString]) -> String {
        args.iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn pulls_from_a_repository_url() {
        assert_eq!(
            line(&pull(&ChartSource::Url(
                "https://argoproj.github.io/argo-helm".to_owned()
            ))),
            "pull argo-cd --repo https://argoproj.github.io/argo-helm --version 10.11.6 --untar --destination /tmp/pulled"
        );
    }

    #[test]
    fn pulls_through_a_repository_entry() {
        assert_eq!(
            line(&pull(&ChartSource::Entry("argo".to_owned()))),
            "pull argo/argo-cd --version 10.11.6 --untar --destination /tmp/pulled"
        );
    }

    #[test]
    fn pulls_from_an_oci_registry() {
        assert_eq!(
            line(&pull(&ChartSource::Oci(
                "ghcr.io/argoproj/argo-helm/".to_owned()
            ))),
            "pull oci://ghcr.io/argoproj/argo-helm/argo-cd --version 10.11.6 --untar --destination /tmp/pulled"
        );
    }
}
