use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use notify::{Event, EventKind, RecursiveMode, Watcher};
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
    let mut notifier = notify::recommended_watcher(tx).context("cannot watch for changes")?;
    let mut watched: Vec<PathBuf> = Vec::new();
    for path in paths {
        let path = canonical(path);
        if watched.iter().any(|w| path.starts_with(w)) {
            continue;
        }
        notifier
            .watch(&path, RecursiveMode::Recursive)
            .with_context(|| format!("cannot watch {}", path.display()))?;
        debug!(path = %path.display(), "watching");
        watched.push(path);
    }
    let ignored: Vec<PathBuf> = ignored.iter().map(|path| canonical(path)).collect();
    while !STOP.load(Ordering::SeqCst) && alive() {
        match rx.recv_timeout(POLL) {
            Ok(Ok(event)) if changes(&event, &ignored) => {
                settle(&rx, &ignored);
                render()?;
            }
            Ok(Err(error)) => warn!(%error, "file watcher error"),
            Ok(Ok(_)) | Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    debug!("watch stopped");
    Ok(())
}

/// Whether `event` changes a file outside the `ignored` directories. Reads
/// are not changes: inotify reports every file a render opens, so counting
/// them would make each render trigger the next.
fn changes(event: &Event, ignored: &[PathBuf]) -> bool {
    if matches!(event.kind, EventKind::Access(_)) {
        return false;
    }
    event.paths.iter().any(|path| {
        let path = canonical(path);
        !ignored.iter().any(|dir| path.starts_with(dir))
    })
}

/// Waits until no change has arrived for [`DEBOUNCE`], dropping the events
/// that did: an editor's save or a checkout is a burst of changes, rendered
/// once.
fn settle(rx: &Receiver<notify::Result<Event>>, ignored: &[PathBuf]) {
    let mut deadline = Instant::now() + DEBOUNCE;
    while let Some(wait) = deadline.checked_duration_since(Instant::now()) {
        match rx.recv_timeout(wait) {
            Ok(Ok(event)) if changes(&event, ignored) => deadline = Instant::now() + DEBOUNCE,
            Ok(_) => {}
            Err(_) => break,
        }
    }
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

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use notify::event::{AccessKind, AccessMode, CreateKind, ModifyKind};
    use notify::{Event, EventKind};

    use super::{canonical, changes};

    fn event(kind: EventKind, path: &str) -> Event {
        Event::new(kind).add_path(PathBuf::from(path))
    }

    #[test]
    fn a_read_is_not_a_change() {
        for kind in [
            AccessKind::Open(AccessMode::Read),
            AccessKind::Close(AccessMode::Read),
            AccessKind::Read,
        ] {
            assert!(!changes(
                &event(EventKind::Access(kind), "/layout/README.md"),
                &[]
            ));
        }
    }

    #[test]
    fn a_write_outside_the_ignored_directories_is_a_change() {
        let ignored = [canonical(Path::new("/layout/site"))];
        let write = |path| event(EventKind::Modify(ModifyKind::Any), path);
        assert!(changes(&write("/layout/README.md"), &ignored));
        assert!(!changes(&write("/layout/site/src/index.md"), &ignored));
        assert!(changes(
            &event(
                EventKind::Create(CreateKind::File),
                "/layout/apps/a/app.yaml"
            ),
            &ignored
        ));
    }
}
