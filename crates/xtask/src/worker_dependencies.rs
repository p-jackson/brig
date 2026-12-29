use std::collections::BTreeSet;
use std::path::Path;

use anyhow::{Result, ensure};

use crate::process::{cargo, read};

const ALLOWED_OF_OURS: [&str; 2] = ["brig-proto", "brig-worker"];
const HOST_SIDE_FAMILIES: [&str; 2] = ["sqlx", "topcoat"];

pub fn check(root: &Path) -> Result<()> {
    let ours = package_names(root, &["--workspace", "--depth", "0"])?;
    let tree = package_names(
        root,
        &[
            "--package",
            "brig-worker",
            "--edges",
            "normal,build",
            "--target",
            "all",
        ],
    )?;
    let forbidden: Vec<&str> = tree
        .iter()
        .map(String::as_str)
        .filter(|name| is_forbidden(name, &ours))
        .collect();
    ensure!(
        forbidden.is_empty(),
        "brig-worker may depend on no crate of ours but brig-proto, nor on sqlx or Topcoat, \
         but its dependency tree holds: {}",
        forbidden.join(", ")
    );
    Ok(())
}

fn is_forbidden(name: &str, ours: &BTreeSet<String>) -> bool {
    let another_of_ours = ours.contains(name) && !ALLOWED_OF_OURS.contains(&name);
    let host_side = HOST_SIDE_FAMILIES.iter().any(|family| {
        name.strip_prefix(family)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(['-', '_']))
    });
    another_of_ours || host_side
}

fn package_names(root: &Path, selection: &[&str]) -> Result<BTreeSet<String>> {
    let tree = read(
        cargo(root)
            .args(["tree", "--locked", "--prefix", "none", "--format", "{p}"])
            .args(selection),
    )?;
    Ok(tree
        .lines()
        .filter_map(|line| line.split_whitespace().next())
        .map(str::to_owned)
        .collect())
}

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::TempDir;

    use super::*;
    use crate::process::run;

    fn write_package(root: &Path, directory: &str, name: &str, dependencies: &str) {
        let package = root.join(directory);
        fs::create_dir_all(package.join("src")).unwrap();
        fs::write(package.join("src/lib.rs"), "").unwrap();
        fs::write(
            package.join("Cargo.toml"),
            format!(
                "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n{dependencies}"
            ),
        )
        .unwrap();
    }

    fn workspace(proto_dependencies: &str, worker_dependencies: &str) -> TempDir {
        let directory = TempDir::new().unwrap();
        let root = directory.path();
        fs::write(
            root.join("Cargo.toml"),
            "[workspace]\nmembers = [\"crates/*\"]\nexclude = [\"outside\"]\nresolver = \"3\"\n",
        )
        .unwrap();
        write_package(root, "outside/sqlx", "sqlx", "");
        write_package(root, "outside/sqlx-core", "sqlx-core", "");
        write_package(root, "outside/topcoat", "topcoat", "");
        write_package(root, "outside/harmless", "harmless", "");
        write_package(root, "crates/brig-domain", "brig-domain", "");
        write_package(root, "crates/brig-proto", "brig-proto", proto_dependencies);
        write_package(
            root,
            "crates/brig-worker",
            "brig-worker",
            worker_dependencies,
        );
        run(cargo(root).args(["generate-lockfile", "--offline", "--quiet"])).unwrap();
        directory
    }

    fn assert_refused(directory: &TempDir, names: &str) {
        let message = check(directory.path()).unwrap_err().to_string();
        assert!(message.ends_with(&format!("holds: {names}")), "{message}");
    }

    #[test]
    fn accepts_brig_proto_and_an_outside_crate() {
        let directory = workspace(
            "",
            "[dependencies]\n\
             brig-proto = { path = \"../brig-proto\" }\n\
             harmless = { path = \"../../outside/harmless\" }\n",
        );
        check(directory.path()).unwrap();
    }

    #[test]
    fn refuses_another_crate_of_ours() {
        let directory = workspace(
            "",
            "[dependencies]\nbrig-domain = { path = \"../brig-domain\" }\n",
        );
        assert_refused(&directory, "brig-domain");
    }

    #[test]
    fn refuses_a_crate_of_ours_reached_through_brig_proto() {
        let directory = workspace(
            "[dependencies]\nbrig-domain = { path = \"../brig-domain\" }\n",
            "[dependencies]\nbrig-proto = { path = \"../brig-proto\" }\n",
        );
        assert_refused(&directory, "brig-domain");
    }

    #[test]
    fn refuses_sqlx_and_topcoat() {
        let directory = workspace(
            "",
            "[dependencies]\n\
             sqlx = { path = \"../../outside/sqlx\" }\n\
             topcoat = { path = \"../../outside/topcoat\" }\n",
        );
        assert_refused(&directory, "sqlx, topcoat");
    }

    #[test]
    fn refuses_part_of_the_sqlx_family_as_a_build_dependency_of_one_platform() {
        let directory = workspace(
            "",
            "[target.'cfg(target_os = \"macos\")'.build-dependencies]\n\
             sqlx-core = { path = \"../../outside/sqlx-core\" }\n",
        );
        assert_refused(&directory, "sqlx-core");
    }
}
