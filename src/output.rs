//! The output directory of a command that renders the layout into files:
//! `docs render` and `render`.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use crate::validate::source::normalise;
use crate::validate::{entries, is_dir};

/// Refuses an `out` that would destroy or feed the layout, one holding a
/// layout root or inside a directory the layout reads, and a non-empty `out`
/// unless `clean` is set.
///
/// # Errors
///
/// In those cases, and when `out` or the current directory cannot be read.
pub fn check(out: &Path, catalog: &Path, platform: &Path, clean: bool) -> Result<()> {
    let absolute_out = absolute(out)?;
    for root in [catalog, platform] {
        let root = absolute(root)?;
        if root.starts_with(&absolute_out) {
            bail!(
                "{} holds the layout root {}: render elsewhere",
                out.display(),
                root.display()
            );
        }
        for read in ["apps", "lib", "envs", "clusters", "docs"] {
            if absolute_out.starts_with(root.join(read)) {
                bail!(
                    "{} is inside {}, which the layout reads: render elsewhere",
                    out.display(),
                    root.join(read).display()
                );
            }
        }
    }
    if is_dir(out)? && !entries(out)?.is_empty() && !clean {
        bail!(
            "{} is not empty: pass --clean to empty it before rendering",
            out.display()
        );
    }
    Ok(())
}

/// Creates `out`, emptied first when `clean` is set.
pub(crate) fn prepare(out: &Path, clean: bool) -> Result<()> {
    if clean && is_dir(out)? {
        for entry in entries(out)? {
            let path = entry.path();
            if is_dir(&path)? {
                fs::remove_dir_all(&path).with_context(|| unwritable(&path))?;
            } else {
                fs::remove_file(&path).with_context(|| unwritable(&path))?;
            }
        }
    }
    fs::create_dir_all(out).with_context(|| unwritable(out))
}

/// Writes `content` to `output`, a path relative to `out`.
pub(crate) fn write(out: &Path, output: &str, content: &str) -> Result<()> {
    let path = out.join(output);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).with_context(|| unwritable(parent))?;
    }
    fs::write(&path, content).with_context(|| unwritable(&path))
}

pub(crate) fn unwritable(path: &Path) -> String {
    format!("cannot write {}", path.display())
}

fn absolute(path: &Path) -> Result<PathBuf> {
    let path = if path.is_absolute() {
        path.to_owned()
    } else {
        std::env::current_dir()?.join(path)
    };
    Ok(normalise(&path))
}
