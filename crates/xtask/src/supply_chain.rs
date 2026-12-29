use anyhow::Result;

use crate::process::run;
use crate::tools::Tools;

const MANIFESTS: [&str; 2] = ["Cargo.toml", "fuzz/Cargo.toml"];

pub fn check(tools: &Tools, which: &str) -> Result<()> {
    for manifest in MANIFESTS {
        run(tools
            .cargo_deny()
            .args(["--locked", "--manifest-path", manifest])
            .args(["--config", "deny.toml", "check", which]))?;
    }
    Ok(())
}
