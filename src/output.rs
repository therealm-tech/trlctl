//! The output directory of a command that renders the layout into files:
//! `docs render`, `render` and `sbom`.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use crate::validate::source::normalise;
use crate::validate::{entries, is_dir};

/// The directories of a layout root that the layout reads.
const READ: [&str; 5] = ["apps", "lib", "envs", "clusters", "docs"];

/// Refuses a `cache` directory that `out` holds, which `--clean` would empty
/// on every run, or that sits where the layout reads files.
///
/// # Errors
///
/// In those cases, and when the current directory cannot be read.
pub fn check_cache(cache: &Path, out: &Path, catalog: &Path, platform: &Path) -> Result<()> {
    let absolute_cache = absolute(cache)?;
    if absolute_cache.starts_with(absolute(out)?) {
        bail!(
            "the cache {} is inside {}, which render writes: keep it elsewhere",
            cache.display(),
            out.display()
        );
    }
    for root in [catalog, platform] {
        let root = absolute(root)?;
        for read in READ {
            if absolute_cache.starts_with(root.join(read)) {
                bail!(
                    "the cache {} is inside {}, which the layout reads: keep it elsewhere",
                    cache.display(),
                    root.join(read).display()
                );
            }
        }
    }
    Ok(())
}

/// Refuses an `out` that would destroy or feed the layout, one holding one
/// of its layout `roots` or inside a directory the layout reads, and a
/// non-empty `out` unless `clean` is set.
///
/// # Errors
///
/// In those cases, and when `out` or the current directory cannot be read.
pub fn check(out: &Path, roots: &[&Path], clean: bool) -> Result<()> {
    check_location(out, roots)?;
    if is_dir(out)? && !entries(out)?.is_empty() && !clean {
        bail!(
            "{} is not empty: pass --clean to empty it before rendering",
            out.display()
        );
    }
    Ok(())
}

/// Refuses an `out` as [`check`] does, but for one `file` of it: the other
/// files of `out` are left alone, and `file` is refused unless `clean` is
/// set, which replaces it.
///
/// # Errors
///
/// In those cases, and when `out` or the current directory cannot be read.
pub fn check_file(out: &Path, roots: &[&Path], file: &str, clean: bool) -> Result<()> {
    check_location(out, roots)?;
    if out.join(file).exists() && !clean {
        bail!(
            "{} exists: pass --clean to replace it",
            out.join(file).display()
        );
    }
    Ok(())
}

fn check_location(out: &Path, roots: &[&Path]) -> Result<()> {
    let absolute_out = absolute(out)?;
    for root in roots {
        let root = absolute(root)?;
        if root.starts_with(&absolute_out) {
            bail!(
                "{} holds the layout root {}: render elsewhere",
                out.display(),
                root.display()
            );
        }
        for read in READ {
            if absolute_out.starts_with(root.join(read)) {
                bail!(
                    "{} is inside {}, which the layout reads: render elsewhere",
                    out.display(),
                    root.join(read).display()
                );
            }
        }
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
