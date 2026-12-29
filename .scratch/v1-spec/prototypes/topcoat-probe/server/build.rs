//! Pass 2 of the two-pass single-binary build: when PROBE_EMBED_ASSETS names
//! a bundle directory, generate a table of include_bytes! for every file in
//! it and switch on cfg(embedded_assets).
use std::{env, fmt::Write, fs, path::PathBuf};

fn main() {
    println!("cargo::rerun-if-env-changed=PROBE_EMBED_ASSETS");
    println!("cargo::rustc-check-cfg=cfg(embedded_assets)");
    let Ok(dir) = env::var("PROBE_EMBED_ASSETS") else { return };
    let dir = fs::canonicalize(&dir).expect("PROBE_EMBED_ASSETS must name an existing bundle directory");
    println!("cargo::rerun-if-changed={}", dir.display());
    let mut names: Vec<String> = fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert!(names.iter().any(|n| n == "manifest.toml"), "no manifest.toml in {}", dir.display());
    let mut table = String::from("pub static FILES: &[(&str, &[u8])] = &[\n");
    for name in &names {
        let path = dir.join(name);
        writeln!(table, "    ({name:?}, include_bytes!({path:?})),").unwrap();
    }
    table.push_str("];\n");
    fs::write(PathBuf::from(env::var("OUT_DIR").unwrap()).join("embedded.rs"), table).unwrap();
    println!("cargo::rustc-cfg=embedded_assets");
}
