use std::collections::BTreeSet;

use super::model::{Export, Repo};
use crate::urls::to_https;

/// The placeholder of `--source-url` the path of a file in its repository
/// replaces.
pub const PATH: &str = "{path}";

/// Where a file of a role's repository can be read on its forge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Forge {
    kind: Kind,
    /// The layout root inside the repository, ending with `/` unless empty.
    prefix: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Kind {
    /// `https://github.com/org/repo`, at a revision.
    GitHub { base: String, revision: String },
    /// `https://gitlab.example.com/group/repo`, at a revision.
    GitLab { base: String, revision: String },
    /// A URL with `{path}` in it, from `--source-url`.
    Template(String),
}

impl Forge {
    /// The forge of a role as the clusters name it: the repository they all
    /// read the role from, at the revision they all read it at, else at the
    /// repository's default branch. `None` when the clusters disagree on the
    /// repository, or when its forge is neither GitHub nor GitLab.
    #[must_use]
    pub fn from_clusters<'a>(repos: impl IntoIterator<Item = &'a Repo>) -> Option<Self> {
        let repos: Vec<&Repo> = repos.into_iter().collect();
        // One repository may be written in several forms (`git@host:org/repo`,
        // `https://host/org/repo.git`): compare their web addresses.
        let places: BTreeSet<(String, String)> = repos
            .iter()
            .map(|repo| Some((web_address(&repo.url)?, prefix(&repo.path))))
            .collect::<Option<_>>()?;
        let [(base, path)] = &places.into_iter().collect::<Vec<_>>()[..] else {
            return None;
        };
        let (base, path) = (base.clone(), path.clone());
        let revisions: BTreeSet<&str> = repos.iter().map(|repo| repo.revision.as_str()).collect();
        let revision = match revisions.into_iter().collect::<Vec<_>>()[..] {
            [revision] => revision.to_owned(),
            _ => "HEAD".to_owned(),
        };
        let host = url::Url::parse(&base).ok()?.host_str()?.to_owned();
        let kind = if host == "github.com" {
            Kind::GitHub { base, revision }
        } else if host.split('.').any(|label| label == "gitlab") {
            Kind::GitLab { base, revision }
        } else {
            return None;
        };
        Some(Self { kind, prefix: path })
    }

    /// A forge given as a URL with `{path}` in it, for a layout root at
    /// `path` in the repository.
    #[must_use]
    pub fn from_template(template: &str, path: &str) -> Self {
        Self {
            kind: Kind::Template(template.to_owned()),
            prefix: prefix(path),
        }
    }

    /// The URL of the file or directory at `path`, relative to the layout root.
    #[must_use]
    pub fn link(&self, path: &str, directory: bool) -> String {
        let path = format!("{}{path}", self.prefix).replace(' ', "%20");
        let view = if directory { "tree" } else { "blob" };
        match &self.kind {
            Kind::GitHub { base, revision } => format!("{base}/{view}/{revision}/{path}"),
            Kind::GitLab { base, revision } => format!("{base}/-/{view}/{revision}/{path}"),
            Kind::Template(template) => template.replace(PATH, &path),
        }
    }
}

/// The `https://host/org/repo` address of a Git URL.
fn web_address(url: &str) -> Option<String> {
    let https = to_https(url)?;
    Some(
        https
            .trim_end_matches('/')
            .trim_end_matches(".git")
            .to_owned(),
    )
}

fn prefix(path: &str) -> String {
    let path = path.trim_matches('/');
    if path.is_empty() {
        String::new()
    } else {
        format!("{path}/")
    }
}

/// The forges of the two roles: from `template` when given, else from the
/// repositories the clusters name.
#[must_use]
pub fn forges(model: &Export, template: Option<&str>) -> (Option<Forge>, Option<Forge>) {
    let clusters = || model.platform.clusters.values();
    let catalog = || clusters().map(|cluster| &cluster.repo.catalog);
    let platform = || clusters().map(|cluster| &cluster.repo.platform);
    let common_path = |repos: Vec<&Repo>| {
        let paths: BTreeSet<&str> = repos.iter().map(|repo| repo.path.as_str()).collect();
        paths.into_iter().next().unwrap_or_default().to_owned()
    };
    match template {
        Some(template) => (
            Some(Forge::from_template(
                template,
                &common_path(catalog().collect()),
            )),
            Some(Forge::from_template(
                template,
                &common_path(platform().collect()),
            )),
        ),
        None => (
            Forge::from_clusters(catalog()),
            Forge::from_clusters(platform()),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::{Forge, Repo};

    fn repo(url: &str, revision: &str, path: &str) -> Repo {
        Repo {
            url: url.to_owned(),
            revision: revision.to_owned(),
            path: path.to_owned(),
        }
    }

    #[test]
    fn links_to_github_at_the_revision_the_clusters_read() {
        let repos = [
            repo("git@github.com:org/gitops.git", "main", ""),
            repo("https://github.com/org/gitops.git", "main", ""),
        ];
        let forge = Forge::from_clusters(&repos).unwrap();
        assert_eq!(
            forge.link("ARCHITECTURE.md", false),
            "https://github.com/org/gitops/blob/main/ARCHITECTURE.md"
        );
        assert_eq!(
            forge.link("clusters/lab", true),
            "https://github.com/org/gitops/tree/main/clusters/lab"
        );
    }

    #[test]
    fn links_to_the_default_branch_when_revisions_differ() {
        let repos = [
            repo("https://gitlab.example.com/group/gitops", "main", "layout"),
            repo("https://gitlab.example.com/group/gitops", "v1.0", "layout"),
        ];
        assert_eq!(
            Forge::from_clusters(&repos)
                .unwrap()
                .link("my file.md", false),
            "https://gitlab.example.com/group/gitops/-/blob/HEAD/layout/my%20file.md"
        );
    }

    #[test]
    fn knows_no_forge_for_unknown_hosts_or_disagreeing_clusters() {
        assert_eq!(
            Forge::from_clusters(&[repo("https://git.example.com/org/gitops.git", "main", "")]),
            None
        );
        assert_eq!(
            Forge::from_clusters(&[
                repo("https://github.com/org/a", "main", ""),
                repo("https://github.com/org/b", "main", ""),
            ]),
            None
        );
    }

    #[test]
    fn fills_a_template() {
        let forge = Forge::from_template(
            "https://git.example.com/org/repo/src/branch/main/{path}",
            "/gitops/",
        );
        assert_eq!(
            forge.link("README.md", false),
            "https://git.example.com/org/repo/src/branch/main/gitops/README.md"
        );
    }
}
