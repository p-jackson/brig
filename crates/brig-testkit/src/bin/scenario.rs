use std::env;
use std::path::Path;

use anyhow::{Result, bail};

fn main() -> Result<()> {
    let arguments: Vec<String> = env::args().skip(1).collect();
    let (name, brig_home, holder) = match arguments.as_slice() {
        [name, brig_home] => (name, brig_home, None),
        [name, brig_home, process] => (name, brig_home, Some(process.parse()?)),
        _ => bail!("usage: scenario <name> <directory> [<process that uses it>]"),
    };
    brig_testkit::build_scenario_for(holder, name, Path::new(brig_home))
}
