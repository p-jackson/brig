use std::env;
use std::fs::{self, File, Permissions};
use std::io::{self, ErrorKind};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::client::UsageError;
use crate::clone::Clone;
use crate::notes::NotesFile;

const NAME: &str = "SANDBOX_NAME";
const CLONE: &str = "WORKSPACE_DIR";

pub struct Sandbox {
    home: PathBuf,
}

pub fn clone_directory() -> Result<PathBuf> {
    env::var_os(CLONE)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .with_context(|| format!("{CLONE} does not say where the clone is"))
}

impl Sandbox {
    pub fn from_environment() -> Result<Self, UsageError> {
        let is_sandbox = env::var_os(NAME).is_some_and(|name| !name.is_empty());
        match home_directory() {
            Some(home) if is_sandbox => Ok(Self { home }),
            _ => Err(UsageError::NotASandbox),
        }
    }

    fn working_directory(&self) -> PathBuf {
        self.home.join("workspace")
    }

    pub fn wait_to_be_alone(&self) -> Result<File> {
        let (path, file) = lock_file(&self.home)?;
        file.lock()
            .with_context(|| format!("could not lock {}", path.display()))?;
        Ok(file)
    }

    pub fn forget_the_lost_task(&self) -> Result<()> {
        NotesFile::in_home(self.home.clone()).forget_the_lost_task()
    }

    pub fn reset_with_a_clone(&self, lock: &File) -> Result<String> {
        self.delete_memory()?;
        let clone = clone_directory()?;
        let branch = Clone::at(&clone, lock)?.reset()?;
        Ok(format!(
            "the clone was reset, and {} is at {branch} with no local branch",
            clone.display()
        ))
    }

    pub fn reset_without_a_clone(&self) -> Result<String> {
        self.delete_memory()?;
        let directory = self.working_directory();
        if !is_directory(&directory)? {
            delete(&directory).with_context(|| could_not_delete(&directory))?;
        }
        fs::create_dir_all(&directory)
            .with_context(|| format!("could not make {}", directory.display()))?;
        let _ = let_owner_change(&directory);
        for path in entries(&directory)? {
            delete(&path).with_context(|| could_not_delete(&path))?;
        }
        Ok(format!(
            "the reset ran, and {} is empty",
            directory.display()
        ))
    }

    fn delete_memory(&self) -> Result<()> {
        for path in self.memory_directories()? {
            delete(&path).with_context(|| could_not_delete(&path))?;
        }
        Ok(())
    }

    fn memory_directories(&self) -> Result<Vec<PathBuf>> {
        let mut found = entries(&self.home.join(".claude/projects"))?;
        found.retain(|project| project.is_dir());
        Ok(found
            .into_iter()
            .map(|project| project.join("memory"))
            .collect())
    }
}

fn could_not_delete(path: &Path) -> String {
    format!("could not delete {}", path.display())
}

pub fn home_directory() -> Option<PathBuf> {
    env::home_dir().filter(|home| home.is_absolute())
}

pub fn lock_file(home: &Path) -> Result<(PathBuf, File)> {
    let path = home.join(".brig-worker.lock");
    let file = File::create(&path).with_context(|| format!("could not open {}", path.display()))?;
    Ok((path, file))
}

pub fn entries(directory: &Path) -> Result<Vec<PathBuf>> {
    let listed = match fs::read_dir(directory) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        listed => listed.and_then(|entries| {
            entries
                .map(|entry| entry.map(|entry| entry.path()))
                .collect()
        }),
    };
    listed.with_context(|| format!("could not list {}", directory.display()))
}

pub fn is_directory(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => Ok(metadata.is_dir()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error).with_context(|| format!("could not read {}", path.display())),
    }
}

pub fn delete(path: &Path) -> io::Result<()> {
    match delete_as_it_is(path) {
        Err(error) if error.kind() == ErrorKind::PermissionDenied => {
            if let Some(parent) = path.parent() {
                let _ = let_owner_change(parent);
            }
            let_owner_change_all_under(path)?;
            delete_as_it_is(path)
        }
        deleted => deleted,
    }
}

fn let_owner_change_all_under(path: &Path) -> io::Result<()> {
    let mut waiting = vec![path.to_owned()];
    while let Some(path) = waiting.pop() {
        if fs::symlink_metadata(&path)?.is_dir() {
            let_owner_change(&path)?;
            for entry in fs::read_dir(&path)? {
                waiting.push(entry?.path());
            }
        }
    }
    Ok(())
}

pub fn let_owner_change(directory: &Path) -> io::Result<()> {
    let mode = fs::metadata(directory)?.permissions().mode();
    if mode & 0o700 == 0o700 {
        return Ok(());
    }
    fs::set_permissions(directory, Permissions::from_mode(mode | 0o700))
}

fn delete_as_it_is(path: &Path) -> io::Result<()> {
    let deleted = fs::symlink_metadata(path).and_then(|metadata| {
        if metadata.is_dir() {
            fs::remove_dir_all(path)
        } else {
            fs::remove_file(path)
        }
    });
    match deleted {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        deleted => deleted,
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::{MetadataExt, symlink};
    use std::time::SystemTime;

    use tempfile::TempDir;

    use super::*;
    use crate::notes::Notes;

    fn sandbox() -> (TempDir, Sandbox) {
        let directory = tempfile::tempdir().unwrap();
        let home = directory.path().to_owned();
        (directory, Sandbox { home })
    }

    fn write(path: &Path) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "text").unwrap();
    }

    fn names(directory: &Path) -> Vec<String> {
        let mut names: Vec<_> = entries(directory)
            .unwrap()
            .iter()
            .map(|path| path.file_name().unwrap().to_str().unwrap().to_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn the_working_directory_is_emptied_in_place() {
        let (_directory, sandbox) = sandbox();
        let working = sandbox.working_directory();
        for file in ["notes.md", ".hidden", "deep/er/file", ".git/config"] {
            write(&working.join(file));
        }
        let before = fs::metadata(&working).unwrap().ino();
        for _ in 0..2 {
            sandbox.reset_without_a_clone().unwrap();
            assert_eq!(names(&working), Vec::<String>::new());
            assert_eq!(fs::metadata(&working).unwrap().ino(), before);
        }
    }

    #[test]
    fn a_lost_task_is_forgotten_even_when_nothing_can_be_written() {
        let (_directory, sandbox) = sandbox();
        let file = NotesFile::in_home(sandbox.home.clone());
        let notes = Notes {
            last_check_in: Some(SystemTime::UNIX_EPOCH),
            last_failed_try: None,
            no_longer_held: None,
        };
        let told = Notes {
            no_longer_held: Some("Task 7 was cancelled: Look into caching".into()),
            ..notes.clone()
        };
        file.write(&told).unwrap();
        sandbox.forget_the_lost_task().unwrap();
        assert_eq!(file.read().unwrap(), notes);

        file.write(&told).unwrap();
        fs::create_dir(sandbox.home.join(".brig-worker.new")).unwrap();
        assert!(file.write(&notes).is_err());
        sandbox.forget_the_lost_task().unwrap();
        assert_eq!(file.read().unwrap(), Notes::default());
    }

    #[test]
    fn a_home_with_nothing_in_it_gets_a_working_directory() {
        let (_directory, sandbox) = sandbox();
        sandbox.reset_without_a_clone().unwrap();
        assert_eq!(names(&sandbox.home), ["workspace"]);
    }

    #[test]
    fn claudes_memory_goes_and_everything_else_of_the_home_stays() {
        let (_directory, sandbox) = sandbox();
        let claude = sandbox.home.join(".claude");
        for file in [
            "projects/-one/memory/MEMORY.md",
            "projects/-one/1.jsonl",
            "projects/-two/memory/deep/note.md",
            "projects/-two/1/subagents/memory/2.jsonl",
            "projects/loose",
            "memory/kept.md",
            "settings.json",
        ] {
            write(&claude.join(file));
        }
        sandbox.reset_without_a_clone().unwrap();
        assert_eq!(names(&claude), ["memory", "projects", "settings.json"]);
        assert_eq!(names(&claude.join("projects/-one")), ["1.jsonl"]);
        assert_eq!(names(&claude.join("projects/-two")), ["1"]);
        assert!(
            claude
                .join("projects/-two/1/subagents/memory/2.jsonl")
                .exists()
        );
        assert!(claude.join("projects/loose").exists());
        assert!(claude.join("memory/kept.md").exists());
    }

    #[test]
    fn what_is_read_only_is_deleted_too() {
        let (_directory, sandbox) = sandbox();
        let working = sandbox.working_directory();
        let project = sandbox.home.join(".claude/projects/-one");
        let elsewhere = sandbox.home.join("elsewhere");
        write(&elsewhere.join("kept"));
        write(&working.join("cache/module/file"));
        write(&project.join("memory/MEMORY.md"));
        symlink(&elsewhere, working.join("cache/link")).unwrap();
        let lock = |path: &Path, mode| {
            fs::set_permissions(path, Permissions::from_mode(mode)).unwrap();
        };
        lock(&elsewhere, 0o500);
        lock(&working.join("cache/module"), 0o000);
        lock(&working.join("cache"), 0o555);
        lock(&working, 0o000);
        lock(&project.join("memory"), 0o500);
        lock(&project, 0o500);
        sandbox.reset_without_a_clone().unwrap();
        assert_eq!(names(&working), Vec::<String>::new());
        assert_eq!(names(&project), Vec::<String>::new());
        assert_eq!(names(&elsewhere), ["kept"]);
        let mode = fs::metadata(&elsewhere).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o500);
    }

    #[test]
    fn a_link_is_deleted_and_what_it_leads_to_is_not() {
        let (_directory, sandbox) = sandbox();
        let elsewhere = sandbox.home.join("elsewhere");
        write(&elsewhere.join("kept"));
        let working = sandbox.working_directory();
        symlink(&elsewhere, &working).unwrap();
        sandbox.reset_without_a_clone().unwrap();
        assert!(is_directory(&working).unwrap());
        symlink(&elsewhere, working.join("directory")).unwrap();
        symlink("gone", working.join("broken")).unwrap();
        let project = sandbox.home.join(".claude/projects/-one");
        fs::create_dir_all(&project).unwrap();
        symlink(&elsewhere, project.join("memory")).unwrap();
        sandbox.reset_without_a_clone().unwrap();
        assert_eq!(names(&working), Vec::<String>::new());
        assert_eq!(names(&project), Vec::<String>::new());
        assert_eq!(names(&elsewhere), ["kept"]);
    }
}
