use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Write};
use std::net::SocketAddr;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Output, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use brig_coordinator::{COMMIT, Paths, VERSION};
use rustix::process::{Pid, Signal, kill_process};
use snapbox::assert::DEFAULT_ACTION_ENV;
use snapbox::{Assert, Redactions};
use tempfile::TempDir;

use crate::alerts::{refuse_real_alerts, sent_alerts};
use crate::browser::opened_addresses;
use crate::program::{apart_from_the_desktop, built_program};
use crate::sbx::SbxStandIn;
use crate::scenario::{alerts_in, empty, opened_in};

const PATIENCE: Duration = Duration::from_secs(20);
const PAUSE: Duration = Duration::from_millis(5);

pub struct BrigHome {
    directory: TempDir,
    root: PathBuf,
    paths: Paths,
    program: PathBuf,
    assert: Assert,
}

impl BrigHome {
    pub fn new(program: impl Into<PathBuf>) -> Result<Self> {
        let directory = tempfile::tempdir()?;
        let root = directory.path().canonicalize()?;
        File::create(root.join("coordinator.log"))?;
        let paths = Paths::under(&root);
        empty(&paths)?;
        let mut redactions = Redactions::new();
        redactions.insert("[HOME]", root.clone())?;
        redactions.insert("[VERSION]", VERSION)?;
        redactions.insert("[COMMIT]", COMMIT)?;
        Ok(Self {
            directory,
            paths,
            root,
            program: program.into(),
            assert: Assert::new()
                .action_env(DEFAULT_ACTION_ENV)
                .redact_with(redactions),
        })
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.root
    }

    #[must_use]
    pub fn paths(&self) -> &Paths {
        &self.paths
    }

    #[must_use]
    pub fn git_settings(&self) -> PathBuf {
        self.root.join("gitconfig")
    }

    pub fn brig(
        &self,
        arguments: impl IntoIterator<Item = impl AsRef<OsStr>>,
    ) -> snapbox::cmd::Command {
        self.command(&self.program)
            .env("BRIG_HOME", &self.root)
            .env("HOME", &self.root)
            .args(arguments)
    }

    pub fn command(&self, program: impl AsRef<OsStr>) -> snapbox::cmd::Command {
        snapbox::cmd::Command::from_std(apart_from_the_desktop(program))
            .with_assert(self.assert.clone())
            .timeout(PATIENCE)
    }

    pub fn start_coordinator(&self) -> Result<RunningCoordinator> {
        let log = File::create(self.log())?;
        self.start_coordinator_logging_to(log)
    }

    pub fn start_coordinator_with(&self, stand_in: &SbxStandIn) -> Result<RunningCoordinator> {
        let mut command = apart_from_the_desktop(&self.program);
        command
            .args(["coordinator", "run"])
            .stdin(Stdio::null())
            .env("SSH_AUTH_SOCK", self.root.join("agent.sock"))
            .envs(stand_in.environment());
        self.start(command, File::create(self.log())?)
    }

    pub fn start_coordinator_logging_to(
        &self,
        stderr: impl Into<Stdio>,
    ) -> Result<RunningCoordinator> {
        let mut command = apart_from_the_desktop(&self.program);
        command.args(["coordinator", "run"]).stdin(Stdio::null());
        self.start(command, stderr)
    }

    pub fn start_coordinator_with_set_clock(&self) -> Result<CoordinatorWithSetClock> {
        let program = built_program("brig-testkit", "coordinator-with-set-clock")?;
        let mut command = apart_from_the_desktop(program);
        command.stdin(Stdio::piped());
        let mut coordinator = self.start(command, File::create(self.log())?)?;
        let child = coordinator.child.as_mut();
        let child = child.context("the Coordinator is gone")?;
        Ok(CoordinatorWithSetClock {
            moves: child.stdin.take().context("its input is not piped")?,
            answers: BufReader::new(child.stdout.take().context("its output is not piped")?),
            _coordinator: coordinator,
        })
    }

    fn start(&self, mut command: Command, stderr: impl Into<Stdio>) -> Result<RunningCoordinator> {
        refuse_real_alerts(&self.paths)?;
        let child = command
            .env("BRIG_HOME", &self.root)
            .env("GIT_CONFIG_GLOBAL", self.git_settings())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .stdout(Stdio::piped())
            .stderr(stderr)
            .spawn()
            .with_context(|| format!("could not start {}", command.get_program().display()))?;
        let mut coordinator = RunningCoordinator {
            child: Some(child),
            log: self.log(),
        };
        coordinator.wait_for(&self.paths.socket())?;
        Ok(coordinator)
    }

    pub fn opened_in_the_browser(&self) -> Result<Vec<String>> {
        Ok(opened_addresses(&opened_in(&self.paths))?)
    }

    pub fn sent_alerts(&self) -> Result<Vec<Vec<String>>> {
        sent_alerts(&alerts_in(&self.paths))
    }

    fn log(&self) -> PathBuf {
        self.directory.path().join("coordinator.log")
    }
}

pub struct RunningCoordinator {
    child: Option<Child>,
    log: PathBuf,
}

pub struct CoordinatorWithSetClock {
    moves: ChildStdin,
    answers: BufReader<ChildStdout>,
    _coordinator: RunningCoordinator,
}

impl CoordinatorWithSetClock {
    pub fn pass(&mut self, duration: Duration) -> Result<()> {
        self.move_clock(&duration.as_secs().to_string())
    }

    pub fn sleep(&mut self, duration: Duration) -> Result<()> {
        self.move_clock(&format!("sleep {}", duration.as_secs()))
    }

    fn move_clock(&mut self, how: &str) -> Result<()> {
        writeln!(self.moves, "{how}")?;
        let mut answer = String::new();
        self.answers.read_line(&mut answer)?;
        ensure!(answer == "moved\n", "the clock was not moved: {answer:?}");
        Ok(())
    }
}

impl RunningCoordinator {
    pub fn log(&self) -> Result<String> {
        Ok(fs::read_to_string(&self.log)?)
    }

    pub fn board_address(&self) -> Result<SocketAddr> {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let log = self.log()?;
            if let Some((_, rest)) = log.split_once("board=http://")
                && let Some((address, _)) = rest.split_once(char::is_whitespace)
            {
                return Ok(address.parse()?);
            }
            if Instant::now() > deadline {
                bail!("the Coordinator did not log the board's address:\n{log}");
            }
            sleep(PAUSE);
        }
    }

    pub fn stop(mut self, signal: Signal) -> Result<Output> {
        let mut child = self.child.take().context("the Coordinator is gone")?;
        let result = signal_and_wait(&mut child, signal);
        if result.is_err() {
            end(&mut child);
        }
        result?;
        let mut output = child.wait_with_output()?;
        output.stderr = fs::read(&self.log)?;
        Ok(output)
    }

    fn wait_for(&mut self, socket: &Path) -> Result<()> {
        let deadline = Instant::now() + PATIENCE;
        while UnixStream::connect(socket).is_err() {
            let child = self.child.as_mut().context("the Coordinator is gone")?;
            if let Some(status) = child.try_wait()? {
                bail!("the Coordinator ended with {status}:\n{}", self.log()?);
            }
            if Instant::now() > deadline {
                bail!("the Coordinator did not start in time:\n{}", self.log()?);
            }
            sleep(PAUSE);
        }
        Ok(())
    }
}

impl Drop for RunningCoordinator {
    fn drop(&mut self) {
        if let Some(child) = &mut self.child {
            end(child);
        }
    }
}

fn signal_and_wait(child: &mut Child, signal: Signal) -> Result<()> {
    kill_process(Pid::from_child(child), signal)?;
    let deadline = Instant::now() + PATIENCE;
    while child.try_wait()?.is_none() {
        if Instant::now() > deadline {
            bail!("the Coordinator did not stop in time");
        }
        sleep(PAUSE);
    }
    Ok(())
}

fn end(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}
