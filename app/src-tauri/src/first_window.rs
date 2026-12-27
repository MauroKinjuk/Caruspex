// One window at a time on Linux: a second start brings the open window to the
// front and ends. The first one holds a lock and listens on a socket, both in
// the runtime folder of the user, which nobody else can open. Windows and
// macOS use the plugin of Tauri; its Linux part needs a D-Bus library with a
// known vulnerability (RUSTSEC-2026-0724).

use std::fs::{File, TryLockError};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

const NAME: &str = "dev.senseiissei.caruspex";

pub(crate) enum Start {
    /// The first window; to be kept until the end.
    First(Doorbell),
    /// Another one runs and has been told to come to the front.
    Shown,
    /// Nobody can tell, so this one starts as usual.
    Unknown,
}

/// What later starts ring.
pub(crate) struct Doorbell {
    listener: UnixListener,
    // Released by the system when the program ends, also after a crash.
    _lock: File,
}

/// `XDG_RUNTIME_DIR`, when the session has one.
pub(crate) fn runtime_dir() -> Option<PathBuf> {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute() && dir.is_dir())
}

pub(crate) fn start(dir: &Path) -> Start {
    let socket = dir.join(format!("{NAME}.sock"));
    let Ok(lock) = File::create(dir.join(format!("{NAME}.lock"))) else {
        return Start::Unknown;
    };
    match lock.try_lock() {
        Ok(()) => {
            // Left behind by a program that was killed; the lock says so.
            let _ = std::fs::remove_file(&socket);
            match UnixListener::bind(&socket) {
                Ok(listener) => Start::First(Doorbell {
                    listener,
                    _lock: lock,
                }),
                Err(_) => Start::Unknown,
            }
        }
        // The other one may be between its lock and its socket.
        Err(TryLockError::WouldBlock) => {
            for _ in 0..20 {
                if UnixStream::connect(&socket).is_ok() {
                    return Start::Shown;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Start::Unknown
        }
        Err(TryLockError::Error(_)) => Start::Unknown,
    }
}

impl Doorbell {
    /// Calls `ring` for every later start, on a thread that sleeps otherwise.
    pub(crate) fn listen(self, ring: impl Fn() + Send + 'static) {
        let _ = std::thread::Builder::new()
            .name("first-window".into())
            .stack_size(128 * 1024)
            .spawn(move || {
                // All of it: with the listener alone the lock would be
                // released here, and the next start would open a window.
                let bell = self;
                while bell.listener.accept().is_ok() {
                    ring();
                }
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("crx-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_second_start_rings_the_first() {
        let dir = folder("ring");
        let Start::First(bell) = start(&dir) else {
            panic!("nobody else runs");
        };
        let (tx, rx) = mpsc::channel();
        bell.listen(move || {
            let _ = tx.send(());
        });
        for _ in 0..2 {
            assert!(matches!(start(&dir), Start::Shown));
            rx.recv_timeout(Duration::from_secs(5)).unwrap();
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn what_a_killed_program_left_is_no_other_window() {
        let dir = folder("left");
        let first = start(&dir);
        assert!(matches!(first, Start::First(_)));
        drop(first);
        assert!(dir.join(format!("{NAME}.sock")).exists());
        assert!(matches!(start(&dir), Start::First(_)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn without_a_folder_it_starts_as_usual() {
        assert!(matches!(
            start(Path::new("/nonexistent/caruspex")),
            Start::Unknown
        ));
    }
}
