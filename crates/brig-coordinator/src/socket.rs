use std::fs::{self, DirBuilder, File, Permissions, TryLockError};
use std::io::{self, ErrorKind};
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, PermissionsExt};
use std::path::{Path, PathBuf};

use tokio::net::{UnixListener, UnixSocket};

use crate::Paths;

/// Why the Coordinator could not take its unix socket.
#[derive(Debug, thiserror::Error)]
pub enum SocketError {
    /// Another Coordinator is running on the same data directory.
    #[error("another Coordinator is already running on {}", .0.display())]
    Held(PathBuf),
    /// The data directory could not be made, or could not be closed to everyone else.
    #[error("could not prepare the data directory {}", path.display())]
    DataDirectory {
        /// The data directory, or the lock file in it.
        path: PathBuf,
        /// What the attempt ended in.
        source: io::Error,
    },
    /// The socket could not be opened.
    #[error("could not listen on {}", path.display())]
    Listen {
        /// The socket.
        path: PathBuf,
        /// What the attempt ended in.
        source: io::Error,
    },
}

const BACKLOG: u32 = 1024;

pub struct SocketHold {
    socket: PathBuf,
    lock: File,
}

impl SocketHold {
    pub fn take(paths: &Paths) -> Result<Self, SocketError> {
        let socket = paths.socket();
        let directory = paths.data_directory();
        prepare(directory).map_err(|source| SocketError::DataDirectory {
            path: directory.to_owned(),
            source,
        })?;
        let lock_file = paths.lock_file();
        let lock = File::options()
            .create(true)
            .append(true)
            .open(&lock_file)
            .and_then(|lock| match lock.try_lock() {
                Ok(()) => Ok(Some(lock)),
                Err(TryLockError::WouldBlock) => Ok(None),
                Err(TryLockError::Error(error)) => Err(error),
            })
            .map_err(|source| SocketError::DataDirectory {
                path: lock_file,
                source,
            })?;
        match lock {
            Some(lock) => Ok(Self { socket, lock }),
            None => Err(SocketError::Held(socket)),
        }
    }

    pub fn listen(&self) -> Result<UnixListener, SocketError> {
        self.open().map_err(|source| SocketError::Listen {
            path: self.socket.clone(),
            source,
        })
    }

    fn open(&self) -> io::Result<UnixListener> {
        remove_socket(&self.socket)?;
        let socket = UnixSocket::new_stream()?;
        socket.bind(&self.socket)?;
        fs::set_permissions(&self.socket, Permissions::from_mode(0o600))?;
        socket.listen(BACKLOG)
    }
}

impl Drop for SocketHold {
    fn drop(&mut self) {
        if let Err(error) = remove_socket(&self.socket) {
            tracing::warn!(%error, "could not remove the socket file");
        }
        if let Err(error) = self.lock.unlock() {
            tracing::warn!(%error, "could not let go of the lock file");
        }
    }
}

fn prepare(directory: &Path) -> io::Result<()> {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(directory)?;
    fs::set_permissions(directory, Permissions::from_mode(0o700))
}

fn remove_socket(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_socket() => fs::remove_file(path),
        Err(error) if error.kind() != ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_that_is_being_started_does_not_hold_the_socket_after_the_coordinator() {
        let home = tempfile::tempdir().unwrap();
        let paths = Paths::under(home.path());
        let hold = SocketHold::take(&paths).unwrap();
        let _inherited = hold.lock.try_clone().unwrap();
        let second = SocketHold::take(&paths);
        assert!(matches!(second, Err(SocketError::Held(_))));
        drop(hold);
        SocketHold::take(&paths).unwrap();
    }
}
