use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File, Permissions};
use std::io::{self, ErrorKind, Read, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;
use std::{env, iter, path, process, thread};

use anyhow::{Context, Result, bail};
use tempfile::TempDir;

use crate::program::built_program;

const PROGRAM: &str = "sbx-stand-in";
const SBX: &str = "sbx";
const HERDR: &str = "herdr";
const LET_GO: &str = "let-go";
const PAUSE: Duration = Duration::from_millis(5);

#[derive(Clone, Debug, Default)]
pub struct Answer {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub status: u8,
    pub variable_of_create: String,
    pub lasts_until_let_go: bool,
    pub lasts_until_call: Vec<OsString>,
    pub uploads_from: Option<PathBuf>,
}

pub struct Call {
    pub arguments: Vec<OsString>,
    pub environment: BTreeMap<OsString, OsString>,
    pub input: Vec<u8>,
    pub process: u32,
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
        let program = built_program("brig-testkit", PROGRAM)?;
        for name in [SBX, HERDR] {
            symlink(&program, bin.join(name))?;
        }
        let inherited = env::var_os("PATH");
        let path =
            env::join_paths(iter::once(bin).chain(inherited.iter().flat_map(env::split_paths)))?;
        Ok(Self { directory, path })
    }

    pub fn without_herdr(mut self) -> Result<Self> {
        let bin = self.directory.path().join("bin");
        fs::remove_file(bin.join(HERDR))?;
        self.path = bin.into();
        Ok(self)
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
        fs::write(entry.join("variable"), &answer.variable_of_create)?;
        if answer.lasts_until_let_go {
            File::create(entry.join("lasts"))?;
        }
        fs::write(
            entry.join("lasts-until-call"),
            encode(&answer.lasts_until_call),
        )?;
        if let Some(clone) = &answer.uploads_from {
            symlink(clone, entry.join("uploads-from"))?;
        }
        Ok(())
    }

    pub fn let_go(&self) -> Result<()> {
        File::create(self.directory.path().join(LET_GO))?;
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
    let called_as = env::args_os().next().map(PathBuf::from);
    let called_as = called_as.context("the sbx stand-in was called with no name")?;
    let root = called_root(&called_as)?;
    let herdr = called_as.file_name().filter(|name| *name == HERDR);
    let arguments: Vec<OsString> = herdr
        .map(ToOwned::to_owned)
        .into_iter()
        .chain(env::args_os().skip(1))
        .collect();
    let mut input = Vec::new();
    if passes_input_on(&arguments) {
        io::stdin().read_to_end(&mut input)?;
    }
    let Some((call, answer)) = record_and_claim(&root, &arguments, &input)? else {
        eprintln!("{}", unexpected_message(&arguments));
        return Ok(ExitCode::FAILURE);
    };
    send(io::stdout(), &answer.stdout)?;
    send(io::stderr(), &answer.stderr)?;
    if answer.lasts_until_let_go {
        while root.exists() && !root.join(LET_GO).exists() {
            thread::sleep(PAUSE);
        }
    }
    if !answer.lasts_until_call.is_empty() {
        while root.exists() && !is_followed_by(&root, &call, &answer.lasts_until_call)? {
            thread::sleep(PAUSE);
        }
    }
    if let Some(clone) = &answer.uploads_from {
        let upload = process::Command::new("git")
            .arg("upload-pack")
            .arg(clone)
            .status()?;
        if !upload.success() {
            return Ok(ExitCode::FAILURE);
        }
    }
    Ok(ExitCode::from(answer.status))
}

fn is_followed_by(root: &Path, call: &Path, first_arguments: &[OsString]) -> Result<bool> {
    let _lock = lock(root)?;
    for later in entries(&root.join("calls"))?.iter().rev() {
        if later.as_path() <= call {
            break;
        }
        if read_call(later)?.arguments.starts_with(first_arguments) {
            return Ok(true);
        }
    }
    Ok(false)
}

fn passes_input_on(arguments: &[OsString]) -> bool {
    let mut arguments = arguments.iter();
    arguments.next().is_some_and(|command| command == "exec")
        && arguments
            .take_while(|argument| argument.as_bytes().starts_with(b"-"))
            .any(|flag| flag == "-i" || flag == "--interactive")
}

fn send(mut stream: impl Write, bytes: &[u8]) -> io::Result<()> {
    match stream.write_all(bytes).and_then(|()| stream.flush()) {
        Err(error) if error.kind() == ErrorKind::BrokenPipe => Ok(()),
        result => result,
    }
}

fn called_root(called_as: &Path) -> Result<PathBuf> {
    let program = env::current_exe()?.canonicalize()?;
    let name = called_as.file_name().unwrap_or_default();
    let path = env::var_os("PATH");
    let on_path = path
        .iter()
        .flat_map(env::split_paths)
        .map(|directory| directory.join(name));
    let link = iter::once(called_as.to_owned())
        .chain(on_path)
        .find(|link| link.canonicalize().is_ok_and(|target| target == program))
        .context("the sbx stand-in cannot tell which test it was called from")?;
    let root = path::absolute(link)?;
    let root = root.ancestors().nth(2);
    Ok(root
        .context("the sbx stand-in is not in a directory of its own")?
        .to_owned())
}

fn record_and_claim(
    root: &Path,
    arguments: &[OsString],
    input: &[u8],
) -> Result<Option<(PathBuf, Answer)>> {
    let _lock = lock(root)?;
    let environment = env::vars_os().flat_map(|(name, value)| [name, value]);
    let call = new_entry(&root.join("calls"))?;
    fs::write(call.join("arguments"), encode(arguments))?;
    fs::write(call.join("environment"), encode(environment))?;
    fs::write(call.join("input"), input)?;
    fs::write(call.join("process"), process::id().to_string())?;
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
    let mut answer = read_answer(entry)?;
    if !answer.variable_of_create.is_empty() {
        let name = OsStr::new(&answer.variable_of_create);
        let value = variable_of_create(root, name)?;
        answer.stdout.extend_from_slice(value.as_bytes());
        answer.stdout.push(b'\n');
    }
    File::create_new(entry.join("claimed"))?;
    File::create_new(call.join("expected"))?;
    Ok(Some((call, answer)))
}

fn variable_of_create(root: &Path, name: &OsStr) -> Result<OsString> {
    for entry in entries(&root.join("calls"))?.iter().rev() {
        let mut call = read_call(entry)?;
        if call.arguments.first().is_some_and(|word| word == "create") {
            return call
                .environment
                .remove(name)
                .with_context(|| format!("sbx create was not given {}", name.display()));
        }
    }
    bail!("sbx create was not called")
}

fn unexpected_message(arguments: &[OsString]) -> String {
    let (program, arguments) = match arguments.split_first() {
        Some((first, rest)) if first == HERDR => (HERDR, rest),
        _ => (SBX, arguments),
    };
    let quoted = arguments
        .iter()
        .map(|argument| format!("{:?}", argument.to_string_lossy()));
    let words: Vec<String> = quoted.collect();
    format!("unexpected call: {program} {}", words.join(" "))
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
        variable_of_create: fs::read_to_string(entry.join("variable"))?,
        lasts_until_let_go: entry.join("lasts").exists(),
        lasts_until_call: decode(&fs::read(entry.join("lasts-until-call"))?),
        uploads_from: fs::read_link(entry.join("uploads-from")).ok(),
    })
}

fn read_call(entry: &Path) -> Result<Call> {
    let environment = decode(&fs::read(entry.join("environment"))?);
    let (variables, _) = environment.as_chunks::<2>();
    Ok(Call {
        arguments: decode(&fs::read(entry.join("arguments"))?),
        environment: variables.iter().cloned().map(Into::into).collect(),
        input: fs::read(entry.join("input"))?,
        process: fs::read_to_string(entry.join("process"))?.parse()?,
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
