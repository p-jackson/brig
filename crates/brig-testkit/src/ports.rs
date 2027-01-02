use std::fs::{self, File};
use std::net::{Ipv4Addr, TcpListener};
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use std::process;

use anyhow::{Context, Result};
use rustix::io::Errno;
use rustix::process::{Pid, test_kill_process};

const FIRST_PORT: u16 = 10_000;
const FIRST_PORT_OF_A_REAL_COORDINATOR: u16 = 24_700;
pub const PORTS_OF_ONE_HOME: u16 = 10;
const SHARES: u16 = (FIRST_PORT_OF_A_REAL_COORDINATOR - FIRST_PORT) / PORTS_OF_ONE_HOME;
const POOL: &str = "/tmp/brig-test-ports";
const SHARE: &str = "share-of-ports";
const NO_PROCESS: &str = "no process";

pub fn worker_ports(home: &Path) -> Result<RangeInclusive<u16>> {
    let share = Pool::of_this_machine().share_of(home, Some(process::id()))?;
    Ok(ports_of(share))
}

pub fn leave_worker_ports_to(holder: Option<u32>, home: &Path) -> Result<()> {
    Pool::of_this_machine().share_of(home, holder)?;
    Ok(())
}

struct Pool<F> {
    directory: PathBuf,
    shares: u16,
    is_free: F,
}

impl Pool<fn(u16) -> bool> {
    fn of_this_machine() -> Self {
        Self {
            directory: POOL.into(),
            shares: SHARES,
            is_free,
        }
    }
}

impl<F: Fn(u16) -> bool> Pool<F> {
    fn share_of(&self, home: &Path, holder: Option<u32>) -> Result<u16> {
        let home = home.canonicalize()?;
        let name = home.to_str().context("the home's path is not UTF-8")?;
        let last_taken = self.directory.join("lock");
        let lock = fs::create_dir_all(&self.directory)
            .and_then(|()| {
                let mut options = File::options();
                options.create(true).append(true).open(&last_taken)
            })
            .with_context(|| format!("could not write to {}", self.directory.display()))?;
        lock.lock()?;
        let share = if let Some(share) = self.taken_before(&home, name) {
            share
        } else {
            let share = self.free_share(number_in(&last_taken))?;
            fs::write(last_taken, share.to_string())?;
            share
        };
        let holder = holder.map_or_else(|| NO_PROCESS.into(), |process| process.to_string());
        fs::write(self.holder_of(share), format!("{holder}\n{name}"))?;
        fs::write(home.join(SHARE), share.to_string())?;
        Ok(share)
    }

    fn taken_before(&self, home: &Path, name: &str) -> Option<u16> {
        let share = number_in(&home.join(SHARE))?;
        let holder = fs::read_to_string(self.holder_of(share)).ok()?;
        let (_, holder) = holder.split_once('\n')?;
        (holder == name).then_some(share)
    }

    fn free_share(&self, last_taken: Option<u16>) -> Result<u16> {
        let next = last_taken.map_or(0, |last| last.saturating_add(1) % self.shares);
        let mut shares = (next..self.shares).chain(0..next);
        let share = shares
            .find(|share| !is_held(&self.holder_of(*share)) && ports_of(*share).all(&self.is_free));
        share.with_context(|| {
            format!(
                "all {} shares of the Worker ports for tests are held or in use: \
                 {} has a file for each, with the process and the home that hold it",
                self.shares,
                self.directory.display()
            )
        })
    }

    fn holder_of(&self, share: u16) -> PathBuf {
        self.directory.join(share.to_string())
    }
}

fn number_in(file: &Path) -> Option<u16> {
    fs::read_to_string(file).ok()?.parse().ok()
}

fn is_held(holder: &Path) -> bool {
    let Ok(holder) = fs::read_to_string(holder) else {
        return false;
    };
    holder.split_once('\n').is_some_and(|(process, home)| {
        let is_running = |process| test_kill_process(process) != Err(Errno::SRCH);
        let is_ended = process != NO_PROCESS
            && !process
                .parse()
                .ok()
                .and_then(Pid::from_raw)
                .is_some_and(is_running);
        !is_ended && Path::new(home).exists()
    })
}

fn is_free(port: u16) -> bool {
    TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_ok()
}

const fn ports_of(share: u16) -> RangeInclusive<u16> {
    let first = FIRST_PORT + share * PORTS_OF_ONE_HOME;
    first..=first + PORTS_OF_ONE_HOME - 1
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::process::Command;
    use std::thread;

    use tempfile::{TempDir, tempdir};

    use super::*;

    fn pool<F: Fn(u16) -> bool>(directory: &TempDir, shares: u16, is_free: F) -> Pool<F> {
        Pool {
            directory: directory.path().join("shares"),
            shares,
            is_free,
        }
    }

    #[test]
    fn each_home_has_a_share_of_its_own_and_finds_it_again() {
        let directory = tempdir().unwrap();
        let pool = pool(&directory, 3, |_| true);
        let [ada, grace, mary] = [(); 3].map(|()| tempdir().unwrap());
        let take = |home: &TempDir| pool.share_of(home.path(), Some(process::id()));
        assert_eq!(take(&ada).unwrap(), 0);
        assert_eq!(take(&grace).unwrap(), 1);
        assert_eq!(take(&ada).unwrap(), 0);
        assert_eq!(take(&mary).unwrap(), 2);

        let late = tempdir().unwrap();
        let refused = take(&late).unwrap_err().to_string();
        assert!(refused.starts_with("all 3 shares"), "{refused}");
        drop(grace);
        assert_eq!(take(&late).unwrap(), 1);
    }

    #[test]
    fn a_share_is_given_back_when_its_process_is_killed_though_the_home_stays() {
        let directory = tempdir().unwrap();
        let pool = pool(&directory, 1, |_| true);
        let [left, next] = [(); 2].map(|()| tempdir().unwrap());
        let mut holder = Command::new("sleep").arg("600").spawn().unwrap();
        pool.share_of(left.path(), Some(holder.id())).unwrap();
        let while_it_runs = pool.share_of(next.path(), Some(process::id()));
        holder.kill().unwrap();
        holder.wait().unwrap();
        while_it_runs.unwrap_err();
        assert_eq!(pool.share_of(next.path(), Some(process::id())).unwrap(), 0);
        pool.share_of(left.path(), Some(process::id())).unwrap_err();
    }

    #[test]
    fn a_share_that_no_process_holds_is_held_while_its_home_is_there() {
        let directory = tempdir().unwrap();
        let pool = pool(&directory, 1, |_| true);
        let [by_hand, next] = [(); 2].map(|()| tempdir().unwrap());
        pool.share_of(by_hand.path(), None).unwrap();
        let take = || pool.share_of(next.path(), Some(process::id()));
        take().unwrap_err();
        drop(by_hand);
        assert_eq!(take().unwrap(), 0);
    }

    #[test]
    fn homes_that_ask_at_the_same_time_get_different_shares() {
        let directory = tempdir().unwrap();
        let pool = pool(&directory, 64, |_| {
            thread::yield_now();
            true
        });
        let homes: Vec<_> = (0..64).map(|_| tempdir().unwrap()).collect();
        let shares: BTreeSet<_> = thread::scope(|scope| {
            let take = |home: &TempDir| pool.share_of(home.path(), Some(process::id())).unwrap();
            let asked: Vec<_> = homes
                .iter()
                .map(|home| scope.spawn(move || take(home)))
                .collect();
            asked
                .into_iter()
                .map(|share| share.join().unwrap())
                .collect()
        });
        assert_eq!(shares.len(), homes.len());
    }

    #[test]
    fn a_share_with_a_port_in_use_is_passed_over() {
        let directory = tempdir().unwrap();
        let home = tempdir().unwrap();
        let in_use = *ports_of(0).end();
        let pool = pool(&directory, 2, |port| port != in_use);
        assert_eq!(pool.share_of(home.path(), Some(process::id())).unwrap(), 1);

        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        assert!(!is_free(listener.local_addr().unwrap().port()));
    }
}
