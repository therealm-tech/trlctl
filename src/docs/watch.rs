use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;

use anyhow::{Context, Result};
use notify_debouncer_mini::new_debouncer;
use notify_debouncer_mini::notify::RecursiveMode;
use signal_hook::consts::{SIGINT, SIGTERM};
use tracing::{debug, warn};

/// Set by `SIGINT` or `SIGTERM`: the loop finishes the render under way,
/// then returns.
static STOP: AtomicBool = AtomicBool::new(false);

/// Edits closer together than this render once.
const DEBOUNCE: Duration = Duration::from_millis(300);

/// How often the loop checks for a stop signal while nothing changes.
const POLL: Duration = Duration::from_millis(200);

/// Calls `render` each time a file under `paths` changes, outside the
/// `ignored` directories, until `SIGINT` or `SIGTERM` arrives, or until
/// `alive` answers `false`.
///
/// # Errors
///
/// When the signal handlers or the file watcher cannot be set up, or when
/// `render` fails; `render` reports what it can recover from itself.
pub fn watch(
    paths: &[&Path],
    ignored: &[&Path],
    mut render: impl FnMut() -> Result<()>,
    mut alive: impl FnMut() -> bool,
) -> Result<()> {
    for signal in [SIGINT, SIGTERM] {
        signal_hook::flag::register(signal, &STOP).context("cannot handle stop signals")?;
    }
    let (tx, rx) = mpsc::channel();
    let mut debouncer = new_debouncer(DEBOUNCE, tx).context("cannot watch for changes")?;
    let mut watched: Vec<PathBuf> = Vec::new();
    for path in paths {
        let path = canonical(path);
        if watched.iter().any(|w| path.starts_with(w)) {
            continue;
        }
        debouncer
            .watcher()
            .watch(&path, RecursiveMode::Recursive)
            .with_context(|| format!("cannot watch {}", path.display()))?;
        debug!(path = %path.display(), "watching");
        watched.push(path);
    }
    let ignored: Vec<PathBuf> = ignored.iter().map(|path| canonical(path)).collect();
    while !STOP.load(Ordering::SeqCst) && alive() {
        match rx.recv_timeout(POLL) {
            Ok(Ok(events)) => {
                let relevant = |path: &Path| {
                    let path = canonical(path);
                    !ignored.iter().any(|dir| path.starts_with(dir))
                };
                if events.iter().any(|event| relevant(&event.path)) {
                    render()?;
                }
            }
            Ok(Err(error)) => warn!(%error, "file watcher error"),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    debug!("watch stopped");
    Ok(())
}

/// `path` with its symbolic links resolved, as the watcher reports paths;
/// for a path that no longer exists, its closest existing ancestor resolved.
fn canonical(path: &Path) -> PathBuf {
    if let Ok(path) = fs::canonicalize(path) {
        return path;
    }
    match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) => canonical(parent).join(name),
        _ => path.to_owned(),
    }
}
