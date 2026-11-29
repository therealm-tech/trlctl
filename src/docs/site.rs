use std::fs;
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::Serialize;

use crate::validate::source::normalise;
use crate::validate::{entries, is_dir};

/// The files of the site, by path, as committed under `src/docs/site/`.
/// `package.json` names the layout roots with placeholders.
const FILES: [(&str, &str); 10] = [
    ("package.json", include_str!("site/package.json")),
    ("package-lock.json", include_str!("site/package-lock.json")),
    ("astro.config.mjs", include_str!("site/astro.config.mjs")),
    (".gitignore", include_str!("site/.gitignore")),
    ("README.md", include_str!("site/README.md")),
    (
        "src/base-links.mjs",
        include_str!("site/src/base-links.mjs"),
    ),
    (
        "src/content.config.mjs",
        include_str!("site/src/content.config.mjs"),
    ),
    (
        "src/route-data.mjs",
        include_str!("site/src/route-data.mjs"),
    ),
    ("src/sidebar.mjs", include_str!("site/src/sidebar.mjs")),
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
    pub catalog: &'a Path,
    pub platform: &'a Path,
}

#[derive(Serialize)]
struct Settings<'a> {
    title: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    site: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    base: Option<String>,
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
    let catalog = argument(&relative_to(&dir, &absolute(options.catalog)?));
    let platform = argument(&relative_to(&dir, &absolute(options.platform)?));
    let settings = serde_json::to_string_pretty(&Settings {
        title: options.title,
        site: options.site,
        base,
    })? + "\n";
    let mut written = Vec::new();
    let generated = [("trlctl-site.json", settings)];
    for (path, content) in FILES
        .iter()
        .map(|(path, content)| {
            let content = if *path == "package.json" {
                content
                    .replace("__CATALOG__", &catalog)
                    .replace("__PLATFORM__", &platform)
            } else {
                (*content).to_owned()
            };
            (*path, content)
        })
        .chain(generated)
    {
        let target = options.dir.join(path);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("cannot create {}", parent.display()))?;
        }
        fs::write(&target, content)
            .with_context(|| format!("cannot write {}", target.display()))?;
        written.push(PathBuf::from(path));
    }
    written.sort();
    Ok(written)
}

fn absolute(path: &Path) -> Result<PathBuf> {
    let path = if path.is_absolute() {
        path.to_owned()
    } else {
        std::env::current_dir()?.join(path)
    };
    Ok(normalise(&path))
}

/// `to` relative to the directory `from`; `to` itself when they share no root.
fn relative_to(from: &Path, to: &Path) -> PathBuf {
    let from: Vec<Component> = from.components().collect();
    let to_components: Vec<Component> = to.components().collect();
    let common = from
        .iter()
        .zip(&to_components)
        .take_while(|(a, b)| a == b)
        .count();
    if common == 0 {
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

/// A path as one shell word of an npm script, inside a JSON string.
fn argument(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    if text
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "._/-".contains(c))
    {
        text
    } else {
        format!("\\\"{}\\\"", text.replace('"', ""))
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::{argument, relative_to};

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
    }

    #[test]
    fn quotes_a_path_the_shell_would_split() {
        assert_eq!(argument(Path::new("../catalog")), "../catalog");
        assert_eq!(
            argument(Path::new("../my catalog")),
            "\\\"../my catalog\\\""
        );
    }
}
