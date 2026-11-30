use std::fs;
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::validate::source::normalise;
use crate::validate::{entries, is_dir};

/// The files trlctl owns in a site, by path, as committed under
/// `src/docs/site/`: `upgrade` rewrites them.
const OWNED: [(&str, &str); 6] = [
    (
        "src/base-links.mjs",
        include_str!("site/src/base-links.mjs"),
    ),
    ("src/links.mjs", include_str!("site/src/links.mjs")),
    (
        "src/content.config.mjs",
        include_str!("site/src/content.config.mjs"),
    ),
    (
        "src/route-data.mjs",
        include_str!("site/src/route-data.mjs"),
    ),
    ("src/sidebar.mjs", include_str!("site/src/sidebar.mjs")),
    ("src/layout.css", include_str!("site/src/layout.css")),
];

/// The files that wire a site to its dependencies, its own once created: a
/// site adds a Starlight plugin there. `upgrade` leaves them as they are and
/// names those that differ from the running version's.
const WIRING: [(&str, &str); 3] = [
    ("package.json", include_str!("site/package.json")),
    ("package-lock.json", include_str!("site/package-lock.json")),
    ("astro.config.mjs", include_str!("site/astro.config.mjs")),
];

/// The site's own content, written once as a starting point.
const STARTER: [(&str, &str); 3] = [
    (".gitignore", include_str!("site/.gitignore")),
    ("README.md", include_str!("site/README.md")),
    (
        "src/content/docs/index.md",
        include_str!("site/src/content/docs/index.md"),
    ),
];

pub struct Options<'a> {
    pub dir: &'a Path,
    pub title: &'a str,
    /// The public URL the site is served at.
    pub site: Option<&'a str>,
    /// The path the site is served under, when not `/`.
    pub base: Option<&'a str>,
    /// Where repository files are read, as a URL with `{path}` in it.
    pub source_url: Option<&'a str>,
    pub catalog: &'a Path,
    pub platforms: &'a [PathBuf],
}

/// The file a site keeps its settings in, which `docs render --site` and
/// `docs serve` read.
pub const SETTINGS: &str = "trlctl-site.json";

/// Where the rendered pages go in a site, and the route they are served at.
pub const LAYOUT_DIR: &str = "src/content/docs/layout";
pub const LAYOUT_ROUTE: &str = "/layout/";

#[derive(Serialize)]
struct Settings<'a> {
    title: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    site: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    base: Option<String>,
    catalog: String,
    platform: Roots,
    #[serde(rename = "sourceUrl", skip_serializing_if = "Option::is_none")]
    source_url: Option<&'a str>,
}

/// The layout roots of the repo platforms: one, or a list of them.
#[derive(Debug, Serialize, Deserialize)]
#[serde(untagged)]
enum Roots {
    One(PathBuf),
    Several(Vec<PathBuf>),
}

impl Roots {
    fn into_vec(self) -> Vec<PathBuf> {
        match self {
            Self::One(root) => vec![root],
            Self::Several(roots) => roots,
        }
    }
}

/// The layout roots of a site, as its settings name them.
#[derive(Debug, Deserialize)]
struct Layout {
    catalog: PathBuf,
    platform: Roots,
    #[serde(rename = "sourceUrl")]
    source_url: Option<String>,
}

/// What rendering a site's pages needs, read from its settings.
#[derive(Debug)]
pub struct Site {
    pub catalog: PathBuf,
    pub platforms: Vec<PathBuf>,
    /// The directory the pages are rendered into.
    pub out: PathBuf,
    /// Where repository files are read, as a URL with `{path}` in it.
    pub source_url: Option<String>,
}

/// Reads the settings of the site in `dir`.
///
/// # Errors
///
/// When `dir` holds no `trlctl-site.json`, or one without `catalog` and
/// `platform`, or whose `platform` is an empty list.
pub fn load(dir: &Path) -> Result<Site> {
    let path = dir.join(SETTINGS);
    let text = fs::read_to_string(&path).with_context(|| {
        format!(
            "cannot read {}: is {} a site `trlctl docs site` created?",
            path.display(),
            dir.display()
        )
    })?;
    let layout: Layout = serde_json::from_str(&text).with_context(|| {
        format!(
            "{} must name the layout's `catalog` and `platform`, a path or a list of paths",
            path.display()
        )
    })?;
    let platforms: Vec<PathBuf> = layout
        .platform
        .into_vec()
        .into_iter()
        .map(|root| dir.join(root))
        .collect();
    if platforms.is_empty() {
        bail!("{} names no `platform`", path.display());
    }
    Ok(Site {
        catalog: dir.join(layout.catalog),
        platforms,
        out: dir.join(LAYOUT_DIR),
        source_url: layout.source_url,
    })
}

/// Creates a Starlight site in `options.dir` that renders the layout with
/// `trlctl docs render`, and returns the files written, relative to it.
///
/// # Errors
///
/// When `dir` is not empty, when `base` does not start with `/`, or when a
/// file cannot be written.
pub fn scaffold(options: &Options) -> Result<Vec<PathBuf>> {
    if is_dir(options.dir)? && !entries(options.dir)?.is_empty() {
        bail!(
            "{} is not empty: create the site in a new directory",
            options.dir.display()
        );
    }
    let base = options
        .base
        .map(|base| {
            if base.starts_with('/') {
                Ok(format!("{}/", base.trim_end_matches('/')))
            } else {
                bail!("--base {base:?} does not start with `/`")
            }
        })
        .transpose()?;
    let dir = absolute(options.dir)?;
    let root = |path: &Path| -> Result<String> {
        Ok(relative_to(&dir, &absolute(path)?)
            .to_string_lossy()
            .replace('\\', "/"))
    };
    let platforms = options
        .platforms
        .iter()
        .map(|platform| Ok(PathBuf::from(root(platform)?)))
        .collect::<Result<Vec<_>>>()?;
    let platform = match <[PathBuf; 1]>::try_from(platforms) {
        Ok([one]) => Roots::One(one),
        Err(several) => Roots::Several(several),
    };
    let settings = serde_json::to_string_pretty(&Settings {
        title: options.title,
        site: options.site,
        base,
        catalog: root(options.catalog)?,
        platform,
        source_url: options.source_url,
    })? + "\n";
    let mut written = Vec::new();
    let generated = [(SETTINGS, settings)];
    for (path, content) in OWNED
        .iter()
        .chain(&WIRING)
        .chain(&STARTER)
        .map(|(path, content)| (*path, (*content).to_owned()))
        .chain(generated)
    {
        write(&options.dir.join(path), &content)?;
        written.push(PathBuf::from(path));
    }
    written.sort();
    Ok(written)
}

/// What upgrading a site changed, and what it left to the site.
#[derive(Debug, PartialEq, Eq)]
pub struct Upgrade {
    /// The files trlctl owns that were rewritten, relative to the site.
    pub written: Vec<PathBuf>,
    /// The site's wiring files that differ from those the running version
    /// creates, left as they are.
    pub differing: Vec<PathBuf>,
}

/// Brings the files trlctl owns in the site in `dir` to the running version,
/// leaving the site's own files as they are.
///
/// # Errors
///
/// When `dir` is not a site, as [`load`] reads it, or when a file cannot be
/// written.
pub fn upgrade(dir: &Path) -> Result<Upgrade> {
    load(dir)?;
    let current = |path: &str, content: &str| {
        fs::read_to_string(dir.join(path)).is_ok_and(|text| text == content)
    };
    let mut written = Vec::new();
    for (path, content) in OWNED {
        if !current(path, content) {
            write(&dir.join(path), content)?;
            written.push(PathBuf::from(path));
        }
    }
    written.sort();
    let differing = WIRING
        .iter()
        .filter(|(path, content)| dir.join(path).is_file() && !current(path, content))
        .map(|(path, _)| PathBuf::from(path))
        .collect();
    Ok(Upgrade { written, differing })
}

fn write(target: &Path, content: &str) -> Result<()> {
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("cannot create {}", parent.display()))?;
    }
    fs::write(target, content).with_context(|| format!("cannot write {}", target.display()))
}

fn absolute(path: &Path) -> Result<PathBuf> {
    let path = if path.is_absolute() {
        path.to_owned()
    } else {
        std::env::current_dir()?.join(path)
    };
    Ok(normalise(&path))
}

/// `to` relative to the directory `from`; `to` itself when they share nothing
/// but the root, where a relative path would climb to it.
fn relative_to(from: &Path, to: &Path) -> PathBuf {
    let from: Vec<Component> = from.components().collect();
    let to_components: Vec<Component> = to.components().collect();
    let common = from
        .iter()
        .zip(&to_components)
        .take_while(|(a, b)| a == b)
        .count();
    let only_root =
        common == 1 && matches!(to_components[0], Component::RootDir | Component::Prefix(_));
    if common == 0 || only_root {
        return to.to_owned();
    }
    let mut relative = PathBuf::new();
    for _ in common..from.len() {
        relative.push("..");
    }
    for component in &to_components[common..] {
        relative.push(component);
    }
    if relative.as_os_str().is_empty() {
        relative.push(".");
    }
    relative
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    use super::{SETTINGS, load, relative_to};

    #[test]
    fn reads_one_layout_root_or_a_list_of_them_for_the_repo_platforms() {
        let dir = tempfile::tempdir().unwrap();
        for (platform, expected) in [
            (r#""..""#, vec![".."]),
            (r#"["..", "../../edge"]"#, vec!["..", "../../edge"]),
        ] {
            fs::write(
                dir.path().join(SETTINGS),
                format!(r#"{{"title": "t", "catalog": "..", "platform": {platform}}}"#),
            )
            .unwrap();
            let site = load(dir.path()).unwrap();
            let expected: Vec<PathBuf> = expected.iter().map(|p| dir.path().join(p)).collect();
            assert_eq!(site.platforms, expected);
        }
        fs::write(
            dir.path().join(SETTINGS),
            r#"{"title": "t", "catalog": "..", "platform": []}"#,
        )
        .unwrap();
        assert!(load(dir.path()).is_err());
    }

    #[test]
    fn relates_the_layout_roots_to_the_site() {
        assert_eq!(
            relative_to(Path::new("/r/site"), Path::new("/r")),
            PathBuf::from("..")
        );
        assert_eq!(
            relative_to(Path::new("/r/docs/site"), Path::new("/r/catalog")),
            PathBuf::from("../../catalog")
        );
        assert_eq!(
            relative_to(Path::new("/r"), Path::new("/r")),
            PathBuf::from(".")
        );
        assert_eq!(
            relative_to(Path::new("/tmp/site"), Path::new("/home/me/gitops")),
            PathBuf::from("/home/me/gitops")
        );
    }
}
