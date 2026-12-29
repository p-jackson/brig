use std::env;
use std::path::Path;

use anyhow::{Result, bail};
use brig_coordinator::Paths;

fn main() -> Result<()> {
    let arguments: Vec<String> = env::args().skip(1).collect();
    let [name, brig_home] = arguments.as_slice() else {
        bail!("usage: scenario <name> <directory>");
    };
    brig_testkit::build_scenario(name, &Paths::under(Path::new(brig_home)))
}
