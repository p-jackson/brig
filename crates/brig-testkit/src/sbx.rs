use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File, Permissions};
use std::io::{self, ErrorKind, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::{env, iter, path, thread};

use anyhow::{Context, Result, ensure};
use serde_json::Value;
use tempfile::TempDir;

const PROGRAM: &str = "sbx-stand-in";

#[derive(Clone, Debug, Default)]
pub struct Answer {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub status: u8,
}

pub struct Call {
    pub arguments: Vec<OsString>,
    pub environment: BTreeMap<OsString, OsString>,
    pub expected: bool,
}

pub struct SbxStandIn {
    directory: TempDir,
    path: OsString,
}

impl SbxStandIn {
    pub fn new() -> Result<Self> {
        let directory = tempfile::Builder::new()
            .permissions(Permissions::from_mode(0o700))
            .tempdir()?;
        let root = directory.path();
        for name in ["bin", "script", "calls"] {
            fs::create_dir(root.join(name))?;
        }
        File::create(root.join("lock"))?;
        let bin = root.join("bin");
        symlink(program()?, bin.join("sbx"))?;
        let inherited = env::var_os("PATH");
        let path =
            env::join_paths(iter::once(bin).chain(inherited.iter().flat_map(env::split_paths)))?;
        Ok(Self { directory, path })
    }

    #[must_use]
    pub fn environment(&self) -> [(&'static str, &OsStr); 1] {
        [("PATH", &self.path)]
    }

    pub fn expect<A: AsRef<OsStr>>(
        &self,
        first_arguments: impl IntoIterator<Item = A>,
        answer: &Answer,
    ) -> Result<()> {
        let root = self.directory.path();
        let _lock = lock(root)?;
        let entry = new_entry(&root.join("script"))?;
        fs::write(entry.join("arguments"), encode(first_arguments))?;
        fs::write(entry.join("stdout"), &answer.stdout)?;
        fs::write(entry.join("stderr"), &answer.stderr)?;
        fs::write(entry.join("status"), [answer.status])?;
        Ok(())
    }

    pub fn calls(&self) -> Result<Vec<Call>> {
        let root = self.directory.path();
        let _lock = lock(root)?;
        entries(&root.join("calls"))?
            .iter()
            .map(|entry| read_call(entry))
            .collect()
    }

    fn complaint(&self) -> Option<String> {
        match self.calls() {
            Ok(calls) => {
                let unexpected: Vec<String> = calls
                    .iter()
                    .filter(|call| !call.expected)
                    .map(|call| unexpected_message(&call.arguments))
                    .collect();
                (!unexpected.is_empty()).then(|| unexpected.join("\n"))
            }
            Err(error) => Some(format!("could not read the calls to sbx: {error:#}")),
        }
    }
}

impl Drop for SbxStandIn {
    fn drop(&mut self) {
        let complaint = self.complaint();
        if thread::panicking() {
            if let Some(complaint) = complaint {
                eprintln!("{complaint}");
            }
        } else {
            assert!(complaint.is_none(), "{}", complaint.unwrap_or_default());
        }
    }
}

pub fn answer_sbx_call() -> Result<ExitCode> {
    let root = called_root()?;
    let arguments: Vec<OsString> = env::args_os().skip(1).collect();
    let Some(answer) = record_and_claim(&root, &arguments)? else {
        eprintln!("{}", unexpected_message(&arguments));
        return Ok(ExitCode::FAILURE);
    };
    send(io::stdout(), &answer.stdout)?;
    send(io::stderr(), &answer.stderr)?;
    Ok(ExitCode::from(answer.status))
}

fn send(mut stream: impl Write, bytes: &[u8]) -> io::Result<()> {
    match stream.write_all(bytes).and_then(|()| stream.flush()) {
        Err(error) if error.kind() == ErrorKind::BrokenPipe => Ok(()),
        result => result,
    }
}

fn called_root() -> Result<PathBuf> {
    let program = env::current_exe()?.canonicalize()?;
    let called_as = env::args_os().next().map(PathBuf::from);
    let path = env::var_os("PATH");
    let on_path = path
        .iter()
        .flat_map(env::split_paths)
        .map(|directory| directory.join("sbx"));
    let link = called_as
        .into_iter()
        .chain(on_path)
        .find(|link| link.canonicalize().is_ok_and(|target| target == program))
        .context("the sbx stand-in cannot tell which test it was called from")?;
    let root = path::absolute(link)?;
    let root = root.ancestors().nth(2);
    Ok(root
        .context("the sbx stand-in is not in a directory of its own")?
        .to_owned())
}

fn record_and_claim(root: &Path, arguments: &[OsString]) -> Result<Option<Answer>> {
    let _lock = lock(root)?;
    let environment = env::vars_os().flat_map(|(name, value)| [name, value]);
    let call = new_entry(&root.join("calls"))?;
    fs::write(call.join("arguments"), encode(arguments))?;
    fs::write(call.join("environment"), encode(environment))?;
    let mut fitting = Vec::new();
    for entry in entries(&root.join("script"))? {
        let first_arguments = decode(&fs::read(entry.join("arguments"))?);
        if !entry.join("claimed").exists() && arguments.starts_with(&first_arguments) {
            fitting.push((first_arguments.len(), entry));
        }
    }
    let Some((_, entry)) = fitting.iter().min_by_key(|(length, _)| Reverse(*length)) else {
        return Ok(None);
    };
    let answer = read_answer(entry)?;
    File::create_new(entry.join("claimed"))?;
    File::create_new(call.join("expected"))?;
    Ok(Some(answer))
}

fn program() -> Result<PathBuf> {
    let beside_the_test = env::current_exe()?
        .ancestors()
        .map(|directory| directory.join(PROGRAM))
        .find(|program| program.is_file());
    beside_the_test.map_or_else(build_program, Ok)
}

fn build_program() -> Result<PathBuf> {
    let output = Command::new(env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args(["build", "--quiet", "--locked", "--message-format", "json"])
        .args(["--package", "brig-testkit", "--bin", PROGRAM])
        .stderr(Stdio::inherit())
        .output()
        .context("could not start cargo to build the sbx stand-in")?;
    ensure!(
        output.status.success(),
        "cargo could not build the sbx stand-in"
    );
    String::from_utf8(output.stdout)?
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find_map(|message| message.get("executable")?.as_str().map(PathBuf::from))
        .context("cargo did not say where it built the sbx stand-in")
}

fn unexpected_message(arguments: &[OsString]) -> String {
    let quoted = arguments
        .iter()
        .map(|argument| format!("{:?}", argument.to_string_lossy()));
    let words: Vec<String> = iter::once("sbx".to_owned()).chain(quoted).collect();
    format!("unexpected call: {}", words.join(" "))
}

fn lock(root: &Path) -> Result<File> {
    let file = File::open(root.join("lock"))?;
    file.lock()?;
    Ok(file)
}

fn new_entry(parent: &Path) -> Result<PathBuf> {
    let entry = parent.join(format!("{:06}", entries(parent)?.len()));
    fs::create_dir(&entry)?;
    Ok(entry)
}

fn entries(parent: &Path) -> Result<Vec<PathBuf>> {
    let mut entries = fs::read_dir(parent)?
        .map(|entry| Ok(entry?.path()))
        .collect::<Result<Vec<_>>>()?;
    entries.sort();
    Ok(entries)
}

fn read_answer(entry: &Path) -> Result<Answer> {
    let status = fs::read(entry.join("status"))?;
    Ok(Answer {
        stdout: fs::read(entry.join("stdout"))?,
        stderr: fs::read(entry.join("stderr"))?,
        status: *status.first().context("a scripted answer has no status")?,
    })
}

fn read_call(entry: &Path) -> Result<Call> {
    let environment = decode(&fs::read(entry.join("environment"))?);
    let (variables, _) = environment.as_chunks::<2>();
    Ok(Call {
        arguments: decode(&fs::read(entry.join("arguments"))?),
        environment: variables.iter().cloned().map(Into::into).collect(),
        expected: entry.join("expected").exists(),
    })
}

fn encode<A: AsRef<OsStr>>(items: impl IntoIterator<Item = A>) -> Vec<u8> {
    let mut bytes = Vec::new();
    for item in items {
        bytes.extend_from_slice(item.as_ref().as_bytes());
        bytes.push(0);
    }
    bytes
}

fn decode(bytes: &[u8]) -> Vec<OsString> {
    bytes
        .split_inclusive(|byte| *byte == 0)
        .map(|item| OsString::from_vec(item.strip_suffix(&[0]).unwrap_or(item).to_vec()))
        .collect()
}
