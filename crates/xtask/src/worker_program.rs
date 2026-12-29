use std::env::consts::ARCH;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail, ensure};

use crate::process::{build_release, cargo, run};

const ELF_64_BIT_LITTLE_ENDIAN: &[u8] = b"\x7fELF\x02\x01";
const MACHINE: usize = 18;
const PROGRAM_HEADERS: usize = 32;
const PROGRAM_HEADER_SIZE: usize = 54;
const PROGRAM_HEADER_COUNT: usize = 56;
const INTERPRETER: u32 = 3;

struct Target {
    name: &'static str,
    linker_variable: &'static str,
    machine: u16,
}

const X86_64: Target = Target {
    name: "x86_64-unknown-linux-musl",
    linker_variable: "CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER",
    machine: 62,
};
const AARCH64: Target = Target {
    name: "aarch64-unknown-linux-musl",
    linker_variable: "CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER",
    machine: 183,
};

pub fn build(root: &Path) -> Result<PathBuf> {
    let target = target_for(ARCH)?;
    run(Command::new("rustup")
        .current_dir(root)
        .args(["--quiet", "target", "add", target.name]))?;
    let program = build_release(
        cargo(root)
            .env("CARGO_BUILD_TARGET", target.name)
            .env("CARGO_ENCODED_RUSTFLAGS", "")
            .env(target.linker_variable, "rust-lld"),
        "brig-worker",
    )?;
    let bytes =
        fs::read(&program).with_context(|| format!("could not read {}", program.display()))?;
    ensure_static(&bytes, target.machine)
        .with_context(|| format!("{} cannot run in a Sandbox", program.display()))?;
    Ok(program)
}

fn target_for(architecture: &str) -> Result<Target> {
    match architecture {
        "x86_64" => Ok(X86_64),
        "aarch64" => Ok(AARCH64),
        _ => bail!("Brig has no Sandbox for {architecture}"),
    }
}

fn ensure_static(program: &[u8], machine: u16) -> Result<()> {
    ensure!(
        program.starts_with(ELF_64_BIT_LITTLE_ENDIAN),
        "it is not a 64-bit Linux program"
    );
    let found = u16::from_le_bytes(read(program, MACHINE)?);
    ensure!(found == machine, "it is for another architecture");
    let start = usize::try_from(u64::from_le_bytes(read(program, PROGRAM_HEADERS)?))?;
    let size = u16::from_le_bytes(read(program, PROGRAM_HEADER_SIZE)?);
    let count = u16::from_le_bytes(read(program, PROGRAM_HEADER_COUNT)?);
    ensure!(count > 0, "it has no program headers");
    for index in 0..usize::from(count) {
        let header = start.saturating_add(index * usize::from(size));
        let kind = u32::from_le_bytes(read(program, header)?);
        ensure!(kind != INTERPRETER, "it is not a static binary");
    }
    Ok(())
}

fn read<const N: usize>(program: &[u8], start: usize) -> Result<[u8; N]> {
    program
        .get(start..)
        .and_then(|rest| rest.first_chunk())
        .copied()
        .context("it is cut short")
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOAD: u32 = 1;
    const DYNAMIC: u32 = 2;

    fn program(machine: u16, headers: &[u32]) -> Vec<u8> {
        let mut program = vec![0; 64];
        program[..6].copy_from_slice(ELF_64_BIT_LITTLE_ENDIAN);
        program[MACHINE..][..2].copy_from_slice(&machine.to_le_bytes());
        program[PROGRAM_HEADERS..][..8].copy_from_slice(&64_u64.to_le_bytes());
        program[PROGRAM_HEADER_SIZE..][..2].copy_from_slice(&56_u16.to_le_bytes());
        let count = u16::try_from(headers.len()).unwrap();
        program[PROGRAM_HEADER_COUNT..][..2].copy_from_slice(&count.to_le_bytes());
        for kind in headers {
            program.extend(kind.to_le_bytes());
            program.extend([0; 52]);
        }
        program
    }

    fn refusal(program: &[u8]) -> String {
        ensure_static(program, X86_64.machine)
            .unwrap_err()
            .to_string()
    }

    #[test]
    fn a_program_with_no_interpreter_is_static() {
        for target in [X86_64, AARCH64] {
            let program = program(target.machine, &[LOAD, DYNAMIC]);
            ensure_static(&program, target.machine).unwrap();
        }
    }

    #[test]
    fn any_other_program_is_refused() {
        let dynamic = program(X86_64.machine, &[LOAD, INTERPRETER]);
        assert_eq!(refusal(&dynamic), "it is not a static binary");
        assert_eq!(refusal(&dynamic[..100]), "it is cut short");
        let other = program(AARCH64.machine, &[LOAD]);
        assert_eq!(refusal(&other), "it is for another architecture");
        let empty = program(X86_64.machine, &[]);
        assert_eq!(refusal(&empty), "it has no program headers");
        assert_eq!(refusal(b"#!/bin/sh"), "it is not a 64-bit Linux program");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn this_test_is_a_real_program_that_is_not_static() {
        let program = fs::read(std::env::current_exe().unwrap()).unwrap();
        let machine = target_for(ARCH).unwrap().machine;
        let error = ensure_static(&program, machine).unwrap_err();
        assert_eq!(error.to_string(), "it is not a static binary");
    }
}
