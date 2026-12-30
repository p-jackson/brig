use std::fs::{self, DirBuilder, Permissions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

const EMBEDDED: Option<&[File]> = include!(concat!(env!("OUT_DIR"), "/embedded.rs"));

struct File {
    path: &'static str,
    executable: bool,
    contents: &'static [u8],
}

const BRIG_WORKER_KIT: &str = "kits/brig-worker";
const GH_STACK_KIT: &str = "kits/gh-stack";

pub struct Unpacked(PathBuf);

pub struct Kits {
    pub brig_worker: PathBuf,
    pub brig_worker_hash: String,
    pub gh_stack: PathBuf,
}

impl Unpacked {
    pub fn assets(&self) -> PathBuf {
        self.0.join("assets")
    }
}

pub fn unpack(data_directory: &Path) -> io::Result<Option<Unpacked>> {
    EMBEDDED
        .map(|files| unpack_files(files, data_directory).map(Unpacked))
        .transpose()
}

pub fn kits(data_directory: &Path) -> io::Result<Option<Kits>> {
    EMBEDDED
        .map(|files| {
            let directory = unpack_files(files, data_directory)?;
            Ok(Kits {
                brig_worker: directory.join(BRIG_WORKER_KIT),
                brig_worker_hash: brig_worker_hash(files),
                gh_stack: directory.join(GH_STACK_KIT),
            })
        })
        .transpose()
}

fn unpack_files(files: &[File], data_directory: &Path) -> io::Result<PathBuf> {
    let directory = data_directory.join(content_hash(files));
    for file in files {
        if !is_there(&directory, file) {
            write_file(&directory, file)?;
        }
    }
    Ok(directory)
}

fn is_there(directory: &Path, file: &File) -> bool {
    let path = directory.join(file.path);
    let executable = path
        .metadata()
        .is_ok_and(|metadata| metadata.permissions().mode() & 0o100 != 0);
    executable == file.executable && fs::read(path).is_ok_and(|contents| contents == file.contents)
}

fn write_file(directory: &Path, file: &File) -> io::Result<()> {
    let path = directory.join(file.path);
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path.parent().unwrap_or(directory))?;
    let mode = if file.executable { 0o755 } else { 0o644 };
    let mut unfinished = tempfile::Builder::new()
        .permissions(Permissions::from_mode(mode))
        .tempfile_in(directory)?;
    unfinished.write_all(file.contents)?;
    unfinished.as_file().sync_all()?;
    unfinished.persist(path)?;
    Ok(())
}

fn content_hash(files: &[File]) -> String {
    hash_of(files.iter().map(|file| (file.path, file)))
}

fn brig_worker_hash(files: &[File]) -> String {
    hash_of(files.iter().filter_map(|file| {
        let path = file.path.strip_prefix(BRIG_WORKER_KIT)?.strip_prefix('/')?;
        Some((path, file))
    }))
}

fn hash_of<'a>(files: impl IntoIterator<Item = (&'a str, &'a File)>) -> String {
    let mut hash = Sha256::new();
    for (path, file) in files {
        for part in [path.as_bytes(), file.contents] {
            hash.update(part.len().to_le_bytes());
            hash.update(part);
        }
        hash.update([u8::from(file.executable)]);
    }
    hash.finalize()
        .iter()
        .flat_map(|byte| [byte >> 4, byte & 0xf])
        .filter_map(|digit| char::from_digit(digit.into(), 16))
        .collect()
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::MetadataExt;

    use super::*;

    const PROGRAM: File = File {
        path: "kits/worker/bin/worker",
        executable: true,
        contents: b"program",
    };
    const STYLE: File = File {
        path: "assets/style.css",
        executable: false,
        contents: b"p {}",
    };

    fn names(directory: &Path) -> Vec<String> {
        let entries = fs::read_dir(directory).unwrap();
        entries
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect()
    }

    #[test]
    fn the_files_are_written_with_their_modes_under_one_directory() {
        let home = tempfile::tempdir().unwrap();
        let data = home.path().join("data");
        let directory = unpack_files(&[STYLE, PROGRAM], &data).unwrap();
        for file in [STYLE, PROGRAM] {
            let path = directory.join(file.path);
            assert_eq!(fs::read(&path).unwrap(), file.contents);
            let mode = fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o100 != 0, file.executable, "{}", file.path);
        }
        assert_eq!(data.metadata().unwrap().permissions().mode() & 0o777, 0o700);
        assert_eq!(names(&data), [content_hash(&[STYLE, PROGRAM])]);
        assert_eq!(names(&directory).len(), 2);
    }

    #[test]
    fn a_file_that_is_lost_or_damaged_is_written_again() {
        let data = tempfile::tempdir().unwrap();
        let files = [STYLE, PROGRAM];
        let directory = unpack_files(&files, data.path()).unwrap();
        let style = directory.join(STYLE.path);
        let program = directory.join(PROGRAM.path);
        let damages: [&dyn Fn() -> io::Result<()>; 4] = [
            &|| fs::remove_file(&style),
            &|| fs::write(&program, "progra"),
            &|| fs::set_permissions(&program, Permissions::from_mode(0o644)),
            &|| fs::remove_dir_all(directory.join("kits")),
        ];
        for damage in damages {
            damage().unwrap();
            assert!(!files.iter().all(|file| is_there(&directory, file)));
            unpack_files(&files, data.path()).unwrap();
            assert!(files.iter().all(|file| is_there(&directory, file)));
        }
    }

    #[test]
    fn a_second_time_writes_nothing() {
        let data = tempfile::tempdir().unwrap();
        let first = unpack_files(&[STYLE], data.path()).unwrap();
        let written = first.join(STYLE.path).metadata().unwrap();
        let changed = data.path().metadata().unwrap().mtime_nsec();

        assert_eq!(unpack_files(&[STYLE], data.path()).unwrap(), first);
        let after = first.join(STYLE.path).metadata().unwrap();
        assert_eq!(after.ino(), written.ino());
        assert_eq!(data.path().metadata().unwrap().mtime_nsec(), changed);
    }

    #[test]
    fn anything_that_differs_gives_another_directory() {
        let renamed = File {
            path: "assets/other.css",
            ..STYLE
        };
        let edited = File {
            contents: b"a {}",
            ..STYLE
        };
        let executable = File {
            executable: true,
            ..STYLE
        };
        let hash = content_hash(&[STYLE]);
        for other in [renamed, edited, executable] {
            assert_ne!(content_hash(&[other]), hash);
        }
        assert_ne!(content_hash(&[STYLE, PROGRAM]), hash);
    }

    #[test]
    fn the_kits_hash_follows_what_is_in_the_kit_and_nothing_else() {
        let program = |contents| File {
            path: "kits/brig-worker/bin/brig-worker",
            executable: true,
            contents,
        };
        let another_kit = File {
            path: "kits/brig-worker-2/bin/brig-worker",
            ..PROGRAM
        };
        let hash = brig_worker_hash(&[program(b"program")]);
        let more = [STYLE, program(b"program"), another_kit];
        assert_eq!(brig_worker_hash(&more), hash);
        assert_ne!(brig_worker_hash(&[program(b"another")]), hash);
        let below_the_kit = File {
            path: "bin/brig-worker",
            ..program(b"program")
        };
        assert_eq!(content_hash(&[below_the_kit]), hash);
    }

    #[test]
    fn the_kit_names_the_version_of_the_brig_worker_in_it() {
        let kit = include_str!("../kits/brig-worker/brig-worker.yaml");
        let version = brig_coordinator::VERSION;
        for line in [
            format!("version: \"{version}\""),
            format!("provides: [\"brig-worker@{version}\"]"),
        ] {
            assert!(kit.lines().any(|found| found == line), "{line}");
        }
    }

    #[test]
    fn the_gh_stack_kit_names_one_release_everywhere() {
        let manifest = include_str!("../kits/gh-stack/manifest.yml");
        let tag = manifest.lines().find_map(|line| line.strip_prefix("tag: "));
        let version = tag.unwrap().strip_prefix('v').unwrap();
        let kit = include_str!("../kits/gh-stack/gh-stack.yaml");
        for line in [
            format!("version: \"{version}\""),
            format!("provides: [\"gh-stack@{version}\"]"),
        ] {
            assert!(kit.lines().any(|found| found == line), "{line}");
        }
        let dockerfile = include_str!("../kits/gh-stack/gh-stack.dockerfile");
        let releases = "https://github.com/github/gh-stack/releases/download";
        assert_eq!(dockerfile.matches(releases).count(), 2);
        for architecture in ["amd64", "arm64"] {
            let program = format!("{releases}/v{version}/linux-{architecture} ");
            assert!(dockerfile.contains(&program), "{program}");
        }
    }
}
