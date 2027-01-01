use std::fs::{self, File};
use std::net::{Ipv4Addr, TcpListener};
use std::ops::RangeInclusive;
use std::path::Path;
use std::sync::Mutex;
use std::{env, process};

use anyhow::{Context, Result, ensure};
use rustix::io::Errno;
use rustix::process::{Pid, test_kill_process};

const BELOW_WHAT_THE_SYSTEM_GIVES_OUT: u16 = 10_000;
pub const PORTS_OF_ONE_PROCESS: u16 = 10;
const SHARES: u16 = 2_000;

static OF_THIS_PROCESS: Mutex<Option<u16>> = Mutex::new(None);

pub fn worker_ports(home: &Path) -> Result<RangeInclusive<u16>> {
    let mut held = OF_THIS_PROCESS
        .lock()
        .ok()
        .context("a test panicked as it took its ports")?;
    if let Some(share) = *held {
        return Ok(ports_of(share));
    }
    let directory = env::temp_dir().join("brig-test-ports");
    let first = process::id() % u32::from(SHARES);
    let share = take_a_share(&directory, home, u16::try_from(first)?)?;
    *held = Some(share);
    Ok(ports_of(share))
}

fn take_a_share(directory: &Path, home: &Path, first: u16) -> Result<u16> {
    fs::create_dir_all(directory)?;
    let lock = File::create(directory.join("lock"))?;
    lock.lock()?;
    let mut shares = (first..SHARES).chain(0..first);
    let share = shares.find(|share| {
        !is_held(&directory.join(share.to_string())) && ports_of(*share).all(is_free)
    });
    let share = share.with_context(|| format!("{} holds every port", directory.display()))?;
    let home = home.to_str().context("the home's path is not UTF-8")?;
    ensure!(Path::new(home).is_dir(), "the home is not there yet");
    fs::write(
        directory.join(share.to_string()),
        format!("{}\n{home}", process::id()),
    )?;
    Ok(share)
}

fn is_held(share: &Path) -> bool {
    let Ok(holder) = fs::read_to_string(share) else {
        return false;
    };
    holder.split_once('\n').is_some_and(|(process, home)| {
        let process = process.parse().ok().and_then(Pid::from_raw);
        let is_running =
            process.is_some_and(|process| test_kill_process(process) != Err(Errno::SRCH));
        is_running || Path::new(home).exists()
    })
}

fn is_free(port: u16) -> bool {
    TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_ok()
}

const fn ports_of(share: u16) -> RangeInclusive<u16> {
    let first = BELOW_WHAT_THE_SYSTEM_GIVES_OUT + share * PORTS_OF_ONE_PROCESS;
    first..=first + PORTS_OF_ONE_PROCESS - 1
}

#[cfg(test)]
mod tests {
    use super::*;

    const ENDED: &str = "2147483647";

    #[test]
    fn a_share_is_passed_over_while_its_process_or_its_home_or_a_port_is_there() {
        let directory = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let shares = directory.path();
        let take = || take_a_share(shares, home.path(), 0).unwrap();
        let first = take();
        let second = take();
        assert!(second > first);

        let holder = shares.join(first.to_string());
        fs::write(&holder, format!("{ENDED}\n{}", home.path().display())).unwrap();
        let third = take();
        assert!(third > second, "its home is there");
        fs::write(&holder, format!("{ENDED}\n/no/such/home")).unwrap();
        let port = (Ipv4Addr::LOCALHOST, *ports_of(first).end());
        let taken = TcpListener::bind(port);
        let fourth = take();
        assert!(fourth > third, "a port of it is taken");
        drop(taken);
        assert_eq!(take(), first);
    }
}
