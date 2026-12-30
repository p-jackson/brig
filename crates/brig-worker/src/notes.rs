use std::fs::{self, File, TryLockError};
use std::io::ErrorKind;
use std::path::PathBuf;
use std::time::SystemTime;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::sandbox::lock_file;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Notes {
    pub last_check_in: Option<SystemTime>,
    pub last_failed_try: Option<SystemTime>,
    pub no_longer_held: Option<String>,
}

pub struct NotesFile {
    home: PathBuf,
}

impl NotesFile {
    pub fn in_home(home: PathBuf) -> Self {
        Self { home }
    }

    pub fn read(&self) -> Result<Notes> {
        let path = self.path();
        match fs::read(&path) {
            Ok(text) => Ok(serde_json::from_slice(&text).unwrap_or_default()),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(Notes::default()),
            Err(error) => Err(error).with_context(|| format!("could not read {}", path.display())),
        }
    }

    pub fn write(&self, notes: &Notes) -> Result<()> {
        let path = self.path();
        let new = path.with_extension("new");
        let text = serde_json::to_vec(notes)?;
        fs::write(&new, text)
            .and_then(|()| fs::rename(&new, &path))
            .with_context(|| format!("could not write {}", path.display()))
    }

    pub fn forget_the_lost_task(&self) -> Result<()> {
        let mut notes = self.read()?;
        if notes.no_longer_held.take().is_none() || self.write(&notes).is_ok() {
            return Ok(());
        }
        let path = self.path();
        fs::remove_file(&path).with_context(|| format!("could not delete {}", path.display()))
    }

    pub fn lock_unless_locked(&self) -> Result<Option<File>> {
        let (path, file) = lock_file(&self.home)?;
        match file.try_lock() {
            Ok(()) => Ok(Some(file)),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(error)) => {
                Err(error).with_context(|| format!("could not lock {}", path.display()))
            }
        }
    }

    fn path(&self) -> PathBuf {
        self.home.join(".brig-worker.json")
    }
}
