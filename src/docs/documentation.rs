use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use anyhow::{Context, Result};
use regex::Regex;

use super::model::{Document, Documentation};
use crate::validate::source::normalise;
use crate::validate::{entries, is_dir, is_file, relative, unreadable};

/// Markdown link and image targets, and HTML `src` attributes: group 1 or 2
/// is the target.
pub(super) static REFERENCE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"\]\(\s*<?([^)\s>]+)>?|<img\b[^>]*?\bsrc\s*=\s*["']([^"']+)["']"#)
        .expect("valid regex")
});

/// The documentation of the place `dir` (layout specification §11.1), with
/// paths relative to the layout root `root` of the repo platform
/// `repository`, or of the repo catalogue when `None`.
pub(super) fn place(root: &Path, repository: Option<usize>, dir: &Path) -> Result<Documentation> {
    let docs_dir = dir.join("docs");
    let readme = document(root, &dir.join("README.md"))?;
    let mut docs = Vec::new();
    for path in markdown_files(&docs_dir)? {
        docs.extend(document(root, &path)?);
    }
    let mut assets: Vec<String> = Vec::new();
    for (path, content) in readme
        .iter()
        .chain(&docs)
        .map(|doc| (root.join(&doc.path), &doc.content))
    {
        for asset in referenced_assets(&path, content, &docs_dir)? {
            assets.push(relative(root, &asset));
        }
    }
    assets.sort();
    assets.dedup();
    Ok(Documentation {
        repository,
        readme,
        docs,
        assets,
    })
}

/// A single documentation file, such as `BOOTSTRAP.md`, when it exists.
pub(super) fn document(root: &Path, path: &Path) -> Result<Option<Document>> {
    if !is_file(path)? {
        return Ok(None);
    }
    let content = fs::read_to_string(path).with_context(|| unreadable(path))?;
    Ok(Some(Document {
        path: relative(root, path),
        content,
    }))
}

fn markdown_files(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    if !is_dir(dir)? {
        return Ok(files);
    }
    for entry in entries(dir)? {
        let path = entry.path();
        if is_dir(&path)? {
            files.extend(markdown_files(&path)?);
        } else if path.extension().is_some_and(|ext| ext == "md") {
            files.push(path);
        }
    }
    files.sort();
    Ok(files)
}

/// The files under `docs_dir`, other than Markdown documents, that the
/// document at `path` references with a relative link or image.
fn referenced_assets(path: &Path, content: &str, docs_dir: &Path) -> Result<Vec<PathBuf>> {
    let base = path.parent().unwrap_or(path);
    let docs_dir = normalise(docs_dir);
    let mut assets = Vec::new();
    for captures in REFERENCE.captures_iter(content) {
        let Some(target) = captures.get(1).or_else(|| captures.get(2)) else {
            continue;
        };
        let target = target.as_str();
        let target = target.split(['#', '?']).next().unwrap_or_default();
        if target.is_empty() || target.starts_with('/') || target.contains(':') {
            continue;
        }
        let candidate = normalise(&base.join(target));
        if candidate.starts_with(&docs_dir)
            && candidate.extension().is_none_or(|ext| ext != "md")
            && is_file(&candidate)?
        {
            assets.push(candidate);
        }
    }
    Ok(assets)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::place;

    #[test]
    fn collects_the_readme_the_docs_and_their_referenced_assets() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let app = root.join("apps/whoami");
        fs::create_dir_all(app.join("docs/img")).unwrap();
        fs::write(
            app.join("README.md"),
            "# whoami\n\n![diagram](docs/img/flow.png) [guide](docs/guide.md)\n",
        )
        .unwrap();
        fs::write(
            app.join("docs/guide.md"),
            "<img src=\"img/shot.png\"> [web](https://example.com/x.png) [up](../README.md)\n",
        )
        .unwrap();
        for asset in ["img/flow.png", "img/shot.png", "img/unused.png"] {
            fs::write(app.join("docs").join(asset), "").unwrap();
        }
        let documentation = place(root, None, &app).unwrap();
        assert_eq!(
            documentation.readme.map(|d| d.path),
            Some("apps/whoami/README.md".to_owned())
        );
        assert_eq!(
            documentation
                .docs
                .iter()
                .map(|d| d.path.as_str())
                .collect::<Vec<_>>(),
            ["apps/whoami/docs/guide.md"]
        );
        assert_eq!(
            documentation.assets,
            [
                "apps/whoami/docs/img/flow.png",
                "apps/whoami/docs/img/shot.png"
            ]
        );
    }

    #[test]
    fn an_undocumented_place_has_empty_documentation() {
        let dir = tempfile::tempdir().unwrap();
        let documentation = place(dir.path(), Some(0), dir.path()).unwrap();
        assert_eq!(documentation.repository, Some(0));
        assert!(documentation.readme.is_none());
        assert!(documentation.docs.is_empty() && documentation.assets.is_empty());
    }
}
