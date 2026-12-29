use std::env;
use std::error::Error;
use std::fmt::Write;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

const EMBED: &str = "BRIG_EMBED";
const KITS: &str = "kits";

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn main() -> Result<()> {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-env-changed={EMBED}");
    let source = match env::var_os(EMBED) {
        Some(prepared) => embed(Path::new(&prepared))?,
        None => "None".into(),
    };
    let generated = PathBuf::from(env::var("OUT_DIR")?).join("embedded.rs");
    fs::write(generated, source)?;
    Ok(())
}

fn embed(prepared: &Path) -> Result<String> {
    let kits = PathBuf::from(env::var("CARGO_MANIFEST_DIR")?).join(KITS);
    let mut files = Vec::new();
    collect(prepared, "", &mut files)?;
    collect(&kits, KITS, &mut files)?;
    files.sort();
    let mut source = String::from("Some(&[\n");
    for (path, file) in files {
        let executable = fs::metadata(&file)?.permissions().mode() & 0o111 != 0;
        let file = file
            .to_str()
            .ok_or_else(|| format!("{} is not UTF-8", file.display()))?;
        writeln!(
            source,
            "File {{ path: {path:?}, executable: {executable}, contents: include_bytes!({file:?}) }},"
        )?;
    }
    source.push_str("])");
    Ok(source)
}

fn collect(directory: &Path, below: &str, files: &mut Vec<(String, PathBuf)>) -> Result<()> {
    println!("cargo::rerun-if-changed={}", directory.display());
    let entries = fs::read_dir(directory)
        .map_err(|error| format!("could not list {}: {error}", directory.display()))?;
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        let name = name
            .to_str()
            .ok_or_else(|| format!("{} is not UTF-8", entry.path().display()))?;
        let path = if below.is_empty() {
            name.to_owned()
        } else {
            format!("{below}/{name}")
        };
        if entry.file_type()?.is_dir() {
            collect(&entry.path(), &path, files)?;
        } else {
            files.push((path, entry.path()));
        }
    }
    Ok(())
}
