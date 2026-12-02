//! The local cache of the charts and Git sources `render` fetches: a chart
//! version is pulled once, a Git revision is fetched on every run unless it is
//! a commit already checked out.

use std::cell::{OnceCell, RefCell};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use tracing::debug;

use super::objects::escape;
use super::tools::{ChartSource, HelmRepository, Tools};
use crate::names::sha256_hex;
use crate::output::unwritable;
use crate::validate::{is_dir, subdirectories};

pub(crate) struct Cache<'a, T> {
    dir: &'a Path,
    tools: &'a T,
    /// Helm's repository entries, listed on the first pull from a URL.
    helm_repositories: OnceCell<Vec<HelmRepository>>,
    /// The entries whose index this run has updated.
    updated: RefCell<HashSet<String>>,
}

impl<'a, T: Tools> Cache<'a, T> {
    pub(crate) fn new(dir: &'a Path, tools: &'a T) -> Self {
        Self {
            dir,
            tools,
            helm_repositories: OnceCell::new(),
            updated: RefCell::default(),
        }
    }

    /// The directory of `chart` at `version` from `repository`, pulled when
    /// the cache does not hold it.
    pub(crate) fn chart(&self, repository: &str, chart: &str, version: &str) -> Result<PathBuf> {
        let dir = self
            .dir
            .join("charts")
            .join(key(repository))
            .join(escape(chart))
            .join(escape(version));
        if is_dir(&dir)? {
            debug!(%repository, %chart, %version, "chart cached");
            return Ok(dir);
        }
        let parent = dir.parent().unwrap_or(self.dir);
        fs::create_dir_all(parent).with_context(|| unwritable(parent))?;
        let pulled = tempfile::tempdir_in(parent).with_context(|| unwritable(parent))?;
        let source = self.source(repository)?;
        self.tools
            .helm_pull(&source, chart, version, pulled.path())?;
        let [(_, untarred)] = <[_; 1]>::try_from(subdirectories(pulled.path())?).map_err(|_| {
            anyhow::anyhow!("`helm pull` of {chart} {version} gave no single chart directory")
        })?;
        settle(&untarred, &dir)?;
        debug!(%repository, %chart, %version, "chart pulled");
        Ok(dir)
    }

    /// Where `helm pull` finds the charts of `repository`. `helm pull --repo`
    /// sends no credentials, not even those of an entry of Helm's repository
    /// configuration with the same URL, so a repository with an entry is
    /// pulled through it, its cached index updated once per run first.
    fn source(&self, repository: &str) -> Result<ChartSource> {
        // The layout writes an OCI registry without a scheme (§8.2).
        if !repository.contains("://") {
            return Ok(ChartSource::Oci(repository.to_owned()));
        }
        let entries = if let Some(entries) = self.helm_repositories.get() {
            entries
        } else {
            let listed = self.tools.helm_repositories()?;
            self.helm_repositories.get_or_init(|| listed)
        };
        let Some(entry) = entries
            .iter()
            .find(|entry| same_url(&entry.url, repository))
        else {
            return Ok(ChartSource::Url(repository.to_owned()));
        };
        if !self.updated.borrow().contains(&entry.name) {
            self.tools.helm_repo_update(&entry.name)?;
            self.updated.borrow_mut().insert(entry.name.clone());
        }
        debug!(%repository, entry = %entry.name, "pulling through Helm's repository entry");
        Ok(ChartSource::Entry(entry.name.clone()))
    }

    /// The files of `revision` of the Git repository `url`, fetched unless
    /// `revision` is a commit the cache holds.
    pub(crate) fn git(&self, url: &str, revision: &str) -> Result<PathBuf> {
        let base = self.dir.join("git").join(key(url));
        if is_commit(revision) && is_dir(&base.join(revision))? {
            debug!(%url, %revision, "commit cached");
            return Ok(base.join(revision));
        }
        fs::create_dir_all(&base).with_context(|| unwritable(&base))?;
        let commit = self
            .tools
            .git_fetch(&base.join("repository.git"), url, revision)?;
        if !is_commit(&commit) {
            bail!("`git fetch` of {url} {revision} gave no commit: {commit:?}");
        }
        let tree = base.join(&commit);
        if is_dir(&tree)? {
            debug!(%url, %revision, %commit, "commit cached");
            return Ok(tree);
        }
        let checkout = tempfile::tempdir_in(&base).with_context(|| unwritable(&base))?;
        let files = checkout.path().join("files");
        self.tools
            .git_checkout(&base.join("repository.git"), &commit, &files)?;
        settle(&files, &tree)?;
        debug!(%url, %revision, %commit, "commit checked out");
        Ok(tree)
    }
}

/// Moves a complete download into place; another run that got there first
/// wins, with the same content.
fn settle(from: &Path, to: &Path) -> Result<()> {
    match fs::rename(from, to) {
        Ok(()) => Ok(()),
        Err(_) if is_dir(to)? => Ok(()),
        Err(error) => Err(error).with_context(|| unwritable(to)),
    }
}

fn same_url(one: &str, other: &str) -> bool {
    one.trim_end_matches('/') == other.trim_end_matches('/')
}

/// A directory name for a repository URL, which holds characters no file name
/// may.
fn key(url: &str) -> String {
    sha256_hex(url)[..16].to_owned()
}

/// A full SHA-1 or SHA-256 commit id, which names one tree forever.
fn is_commit(revision: &str) -> bool {
    matches!(revision.len(), 40 | 64)
        && revision
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use mockall::predicate::eq;

    use super::Cache;
    use crate::render::tools::{ChartSource, HelmRepository, MockTools};

    const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

    fn pull_into(destination: &Path) {
        let chart = destination.join("argo-cd");
        fs::create_dir_all(&chart).unwrap();
        fs::write(chart.join("Chart.yaml"), "name: argo-cd\n").unwrap();
    }

    #[test]
    fn pulls_a_chart_version_once() {
        let dir = tempfile::tempdir().unwrap();
        let mut tools = MockTools::new();
        tools
            .expect_helm_pull()
            .withf(|source, chart, version, _| {
                (source, chart, version)
                    == (
                        &ChartSource::Oci("ghcr.io/argoproj/argo-helm".to_owned()),
                        "argo-cd",
                        "10.11.6",
                    )
            })
            .times(1)
            .returning(|_, _, _, destination| {
                pull_into(destination);
                Ok(())
            });
        let cache = Cache::new(dir.path(), &tools);
        for _ in 0..2 {
            let chart = cache
                .chart("ghcr.io/argoproj/argo-helm", "argo-cd", "10.11.6")
                .unwrap();
            assert!(chart.join("Chart.yaml").is_file());
        }
    }

    #[test]
    fn pulls_each_version_apart() {
        let dir = tempfile::tempdir().unwrap();
        let mut tools = MockTools::new();
        tools
            .expect_helm_repositories()
            .times(1)
            .returning(|| Ok(Vec::new()));
        tools.expect_helm_pull().times(2).returning(|_, _, _, d| {
            pull_into(d);
            Ok(())
        });
        let cache = Cache::new(dir.path(), &tools);
        let one = cache
            .chart("https://charts.example.com", "argo-cd", "1.0.0")
            .unwrap();
        let two = cache
            .chart("https://charts.example.com", "argo-cd", "2.0.0")
            .unwrap();
        assert_ne!(one, two);
    }

    fn entry(name: &str, url: &str) -> HelmRepository {
        HelmRepository {
            name: name.to_owned(),
            url: url.to_owned(),
        }
    }

    #[test]
    fn pulls_a_repository_without_an_entry_by_url() {
        let dir = tempfile::tempdir().unwrap();
        let mut tools = MockTools::new();
        tools
            .expect_helm_repositories()
            .times(1)
            .returning(|| Ok(vec![entry("other", "https://other.example.com")]));
        tools.expect_helm_repo_update().never();
        tools
            .expect_helm_pull()
            .withf(|source, _, _, _| {
                source == &ChartSource::Url("https://charts.example.com".to_owned())
            })
            .times(2)
            .returning(|_, _, _, d| {
                pull_into(d);
                Ok(())
            });
        let cache = Cache::new(dir.path(), &tools);
        for version in ["1.0.0", "2.0.0"] {
            cache
                .chart("https://charts.example.com", "argo-cd", version)
                .unwrap();
        }
    }

    #[test]
    fn pulls_through_the_entry_of_a_repository_updated_once() {
        let dir = tempfile::tempdir().unwrap();
        let mut tools = MockTools::new();
        tools.expect_helm_repositories().times(1).returning(|| {
            Ok(vec![
                entry("other", "https://other.example.com"),
                entry("private", "https://charts.example.com/helm/"),
                entry("again", "https://charts.example.com/helm"),
            ])
        });
        tools
            .expect_helm_repo_update()
            .with(eq("private"))
            .times(1)
            .returning(|_| Ok(()));
        tools
            .expect_helm_pull()
            .withf(|source, _, _, _| source == &ChartSource::Entry("private".to_owned()))
            .times(2)
            .returning(|_, _, _, d| {
                pull_into(d);
                Ok(())
            });
        let cache = Cache::new(dir.path(), &tools);
        for (chart, version) in [
            ("argo-cd", "1.0.0"),
            ("argo-cd", "2.0.0"),
            ("argo-cd", "1.0.0"),
        ] {
            cache
                .chart("https://charts.example.com/helm", chart, version)
                .unwrap();
        }
    }

    #[test]
    fn lists_no_entry_for_a_cached_chart_or_an_oci_registry() {
        let dir = tempfile::tempdir().unwrap();
        let mut tools = MockTools::new();
        tools.expect_helm_repositories().never();
        tools.expect_helm_pull().times(1).returning(|_, _, _, d| {
            pull_into(d);
            Ok(())
        });
        let cache = Cache::new(dir.path(), &tools);
        cache
            .chart("ghcr.io/argoproj/argo-helm", "argo-cd", "1.0.0")
            .unwrap();
        fs::create_dir_all(
            dir.path()
                .join("charts")
                .join(super::key("https://charts.example.com"))
                .join("argo-cd")
                .join("1.0.0"),
        )
        .unwrap();
        cache
            .chart("https://charts.example.com", "argo-cd", "1.0.0")
            .unwrap();
    }

    fn checkout_tools(fetches: usize) -> MockTools {
        let mut tools = MockTools::new();
        tools
            .expect_git_fetch()
            .times(fetches)
            .returning(|_, _, _| Ok(COMMIT.to_owned()));
        tools
            .expect_git_checkout()
            .with(
                mockall::predicate::always(),
                eq(COMMIT),
                mockall::predicate::always(),
            )
            .times(1)
            .returning(|_, _, destination| {
                fs::create_dir_all(destination).unwrap();
                fs::write(destination.join("kustomization.yaml"), "").unwrap();
                Ok(())
            });
        tools
    }

    #[test]
    fn fetches_a_branch_on_every_run_and_checks_its_commit_out_once() {
        let dir = tempfile::tempdir().unwrap();
        let tools = checkout_tools(2);
        let cache = Cache::new(dir.path(), &tools);
        for _ in 0..2 {
            let tree = cache
                .git("https://git.example.com/org/repo.git", "main")
                .unwrap();
            assert!(tree.join("kustomization.yaml").is_file());
            assert!(tree.ends_with(COMMIT));
        }
    }

    #[test]
    fn reads_a_cached_commit_without_fetching() {
        let dir = tempfile::tempdir().unwrap();
        let tools = checkout_tools(1);
        let cache = Cache::new(dir.path(), &tools);
        cache
            .git("https://git.example.com/org/repo.git", "main")
            .unwrap();
        let tree = cache
            .git("https://git.example.com/org/repo.git", COMMIT)
            .unwrap();
        assert!(tree.join("kustomization.yaml").is_file());
    }
}
