use std::fs;
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::Command;

use anyhow::{Result, ensure};
use brig_testkit::{Answer, BrigHome, RunningCoordinator, SbxStandIn, fixture_checkout, git};
use snapbox::str;

use crate::worker::{
    STOCK_SETTINGS, VERSION, assert_history, built_home, failing, is, port_and_token, saying,
    words, worker, worker_add,
};

const ON_GITHUB: &str = "git@github.com:p-jackson/brig.git";
const ELSEWHERE: &str = "https://git.example.com/ada/site.git";
const SANDBOX: &str = "brig-brig-1";
const LEFT_BY_SBX: &str = "refs/sandboxes/brig-brig-1/main";
const TOKEN_COMMAND: &str = "pass show 'github/brig'";
const WRITES_WHAT_IT_WAS_TOLD: &str = r#"#!/bin/sh
echo "Copying"
env | grep '^BRIG_[WSRC]' | sort > "$0.told"
echo "agent=${SSH_AUTH_SOCK-none}" >> "$0.told"
"#;

struct Registered {
    home: BrigHome,
    upstream: PathBuf,
    checkout: PathBuf,
    script: PathBuf,
    _coordinator: RunningCoordinator,
}

impl Registered {
    fn new(origin: &str, more: &[&str]) -> Result<Self> {
        let home = built_home()?;
        let upstream = home.path().join("upstream");
        let checkout = home.path().join("brig");
        let script = home.path().join("setup");
        fixture_checkout(&upstream, "nowhere")?;
        git(home.path(), ["clone", "--quiet", "upstream", "brig"])?;
        git(&checkout, ["remote", "set-url", "origin", origin])?;
        let settings = fs::read_to_string(home.path().join(".gitconfig"))?;
        let settings = format!(
            "{settings}[url \"{}\"]\n\tinsteadOf = {origin}\n",
            upstream.display()
        );
        fs::write(home.path().join(".gitconfig"), settings)?;
        fs::write(upstream.join("newer"), "")?;
        git(&upstream, ["add", "."])?;
        git(&upstream, ["commit", "--quiet", "--message", "Newer"])?;
        write_script(&script, WRITES_WHAT_IT_WAS_TOLD)?;
        let coordinator = home.start_coordinator()?;
        home.brig(["repo", "add", "brig", "brig"])
            .args(more)
            .current_dir(home.path())
            .assert()
            .code(0);
        Ok(Self {
            home,
            upstream,
            checkout,
            script,
            _coordinator: coordinator,
        })
    }

    fn on_github() -> Result<Self> {
        Self::new(
            ON_GITHUB,
            &["--kit", "org/node:1", "--setup", "setup"]
                .into_iter()
                .chain(["--github-token-command", TOKEN_COMMAND])
                .collect::<Vec<_>>(),
        )
    }

    fn add(&self, stand_in: &SbxStandIn, more: &[&str]) -> snapbox::cmd::OutputAssert {
        worker_add(&self.home, stand_in, &["--repo", "brig"])
            .args(more)
            .assert()
    }

    fn has_ref(&self, name: &str) -> bool {
        git(&self.checkout, ["show-ref", "--verify", "--quiet", name]).is_ok()
    }
}

fn write_script(script: &PathBuf, text: &str) -> Result<()> {
    let by_another_process = r#"printf %s "$1" > "$0" && chmod 755 "$0""#;
    let written = Command::new("sh")
        .args(["-c", by_another_process])
        .arg(script)
        .arg(text)
        .status()?;
    ensure!(written.success(), "could not write {}", script.display());
    Ok(())
}

fn in_sandbox<'a>(words: &[&'a str]) -> Vec<&'a str> {
    [&["exec", SANDBOX], words].concat()
}

fn steps() -> Vec<Vec<&'static str>> {
    let configure =
        |words: &[&'static str]| in_sandbox(&[&["git", "config", "--global"], words].concat());
    let github = "url.https://github.com/.insteadOf";
    vec![
        vec!["ls", "--quiet"],
        vec!["create", "claude", "--name", SANDBOX],
        vec!["policy", "allow", "network"],
        vec!["secret", "set", "github"],
        configure(&["user.name"]),
        configure(&["user.email"]),
        configure(&["rerere.enabled"]),
        configure(&["gc.autoDetach"]),
        configure(&["--add", github, "git@github.com:"]),
        configure(&["--add", github, "ssh://git@github.com/"]),
        configure(&[
            "--add",
            "url.https://github.com/p-jackson/brig.git.insteadOf",
        ]),
        configure(&["--add", "url.https://github.com/p-jackson/brig.insteadOf"]),
        in_sandbox(&["cat"]),
        vec!["exec", "--interactive", SANDBOX, "sh"],
        in_sandbox(&["brig-worker", "hello"]),
        in_sandbox(&["sh"]),
        in_sandbox(&["git", "-C"]),
    ]
}

fn expect(stand_in: &SbxStandIn, steps: &[Vec<&str>]) -> Result<()> {
    stand_in.expect(["version"], &saying(VERSION))?;
    for step in steps {
        let answer = if step.last() == Some(&"cat") {
            saying(STOCK_SETTINGS)
        } else {
            Answer::default()
        };
        stand_in.expect(step, &answer)?;
    }
    Ok(())
}

fn expect_removal(stand_in: &SbxStandIn) -> Result<()> {
    stand_in.expect(["ls", "--quiet"], &saying("brig-brig-1\n"))?;
    stand_in.expect(["rm", "--force", SANDBOX], &Answer::default())
}

#[test]
#[ignore = "needs `cargo xtask build`"]
fn it_makes_a_worker_for_a_repository_with_these_calls_to_sbx() {
    let registered = Registered::on_github().unwrap();
    let home = &registered.home;
    let stand_in = SbxStandIn::new().unwrap();
    expect(&stand_in, &steps()).unwrap();
    let one = home.path().join("one");
    fs::create_dir(&one).unwrap();
    worker_add(home, &stand_in, &["--repo", "brig", "--kit", "./one"])
        .current_dir(home.path())
        .assert()
        .code(0)
        .stdout_eq(str![[r#"
Made the Worker brig-1 in the Sandbox brig-brig-1
Next: brig worker open brig-1

"#]])
        .stderr_eq("Copying\n");
    assert!(registered.checkout.join("newer").exists());

    let calls = stand_in.calls().unwrap();
    let (port, _) = port_and_token(&calls).unwrap();
    let made: Vec<_> = calls.iter().map(words).collect();
    let kit = |name: &str| {
        let ending = format!("/kits/{name}");
        let found = made[2].iter().find(|word| word.ends_with(&ending));
        found.unwrap().clone()
    };
    let (brig_worker, gh_stack) = (kit("brig-worker"), kit("gh-stack"));
    for file in ["gh-stack.yaml", "gh-stack.dockerfile", "manifest.yml"] {
        assert!(PathBuf::from(&gh_stack).join(file).is_file(), "{file}");
    }
    let url = format!("BRIG_COORDINATOR_URL=http://host.docker.internal:{port}");
    let clone = registered.checkout.to_str().unwrap();
    let expected = [
        &["create", "claude", "--name", SANDBOX, "--skills", "off"][..],
        &["--kit", &brig_worker, "--kit", &gh_stack],
        &["--kit", "org/node:1", "--kit", one.to_str().unwrap()],
        &["--env", &url, "--env", "BRIG_WORKER_TOKEN"],
        &["--clone", clone],
    ];
    assert_eq!(made[2], expected.concat());
    let token = ["secret", "set", "github", "--sandbox", SANDBOX];
    let command = ["--no-input", "--command", TOKEN_COMMAND];
    assert_eq!(made[4], [&token[..], &command].concat());
    let set: Vec<_> = made
        .iter()
        .filter(|words| words.get(3).is_some_and(|word| word == "config"))
        .map(|words| words[5..].join(" "))
        .collect();
    let upstream = registered.upstream.display();
    assert_eq!(
        set,
        [
            "user.name Ada Lovelace",
            "user.email ada@example.org",
            "rerere.enabled true",
            "gc.autoDetach false",
            "--add url.https://github.com/.insteadOf git@github.com:",
            "--add url.https://github.com/.insteadOf ssh://git@github.com/",
            &format!("--add url.https://github.com/p-jackson/brig.git.insteadOf {ON_GITHUB}"),
            &format!("--add url.https://github.com/p-jackson/brig.insteadOf {upstream}"),
        ]
    );
    let reads_origin = in_sandbox(&["git", "-C", clone, "ls-remote", "origin", "HEAD"]);
    assert_eq!(made[17], reads_origin);
    assert_eq!(made.len(), 18);
    let told = fs::read_to_string(registered.script.with_extension("told")).unwrap();
    assert_eq!(
        told,
        format!(
            "BRIG_CLONE_PATH={clone}\nBRIG_REPOSITORY_NAME=brig\n\
             BRIG_SANDBOX_NAME={SANDBOX}\nBRIG_WORKER_NAME=brig-1\nagent=none\n"
        )
    );
    home.brig(["worker", "list"])
        .env("PATH", "/nowhere")
        .assert()
        .code(0)
        .stdout_eq("brig-1\n  Standing: live\n  Repository: brig\n...\n");
}

#[test]
#[ignore = "needs `cargo xtask build`"]
fn a_step_that_fails_leaves_no_sandbox_no_registration_and_no_refs() {
    let registered = Registered::on_github().unwrap();
    let steps = steps();
    let token = "setting the Repository's GitHub token on the Sandbox failed";
    let git_failed = "setting up git in the Sandbox failed";
    let unread = "the self-check failed: the Sandbox cannot read `origin`";
    let permissions = "\nthe Repository's GitHub token needs these permissions: Contents and Pull \
                       requests, each read and write";
    for (step, named, after) in [
        (3, token, ""),
        (6, git_failed, ""),
        (10, git_failed, ""),
        (16, unread, permissions),
    ] {
        git(&registered.checkout, ["update-ref", LEFT_BY_SBX, "HEAD"]).unwrap();
        let stand_in = SbxStandIn::new().unwrap();
        expect(&stand_in, &steps[..step]).unwrap();
        let said = "Write access to repository not granted.\nfatal: 403";
        stand_in.expect(&steps[step], &failing(said)).unwrap();
        expect_removal(&stand_in).unwrap();
        let copied = if step > 12 { "Copying\n" } else { "" };
        let command = steps[step][0];
        registered.add(&stand_in, &[]).code(1).stdout_eq("").stderr_eq(format!(
            "{copied}error: could not make the Worker brig-1: {named}: `sbx {command}` ended with \
             exit status: 1: {said}{after}\n"
        ));
        let calls = stand_in.calls().unwrap();
        assert!(is(calls.last().unwrap(), "rm"), "{named}");
        let (port, _) = port_and_token(&calls).unwrap();
        assert!(TcpStream::connect(("127.0.0.1", port)).is_err(), "{named}");
        assert!(!registered.has_ref(LEFT_BY_SBX), "{named}");
    }
}

#[test]
#[ignore = "needs `cargo xtask build`"]
fn a_setup_script_that_fails_fails_the_whole_command() {
    let registered = Registered::on_github().unwrap();
    for (text, why) in [
        (
            "#!/bin/sh\necho no >&2\nexit 7\n",
            "ended with exit status: 7",
        ),
        ("#!/nowhere\n", "could not start"),
    ] {
        write_script(&registered.script, text).unwrap();
        let stand_in = SbxStandIn::new().unwrap();
        expect(&stand_in, &steps()[..14]).unwrap();
        expect_removal(&stand_in).unwrap();
        let output = registered.add(&stand_in, &[]).code(1).stdout_eq("");
        let said = String::from_utf8_lossy(&output.get_output().stderr).into_owned();
        assert!(
            said.contains("the Repository's setup script failed: "),
            "{said}"
        );
        assert!(said.contains(why), "{said}");
        assert!(is(stand_in.calls().unwrap().last().unwrap(), "rm"));
    }
}

#[test]
#[ignore = "needs `cargo xtask build`"]
fn another_ones_sandbox_and_its_refs_are_left_alone() {
    let registered = Registered::on_github().unwrap();
    git(&registered.checkout, ["update-ref", LEFT_BY_SBX, "HEAD"]).unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    expect(&stand_in, &[]).unwrap();
    stand_in.expect(["ls"], &saying("brig-brig-1\n")).unwrap();
    registered.add(&stand_in, &[]).code(1);
    assert!(registered.has_ref(LEFT_BY_SBX));

    let stand_in = SbxStandIn::new().unwrap();
    expect(&stand_in, &steps()[..1]).unwrap();
    stand_in.expect(["create"], &failing("taken")).unwrap();
    stand_in.expect(["ls"], &saying("brig-brig-1\n")).unwrap();
    stand_in
        .expect(["exec", SANDBOX, "printenv"], &saying("another\n"))
        .unwrap();
    registered.add(&stand_in, &[]).code(1);
    assert!(registered.has_ref(LEFT_BY_SBX));
}

#[test]
#[ignore = "needs `cargo xtask build`"]
fn a_repository_that_fails_its_check_gets_no_worker() {
    let registered = Registered::on_github().unwrap();
    let refused = |name: &str, stderr: &str| {
        let stand_in = SbxStandIn::new().unwrap();
        expect(&stand_in, &[]).unwrap();
        worker_add(&registered.home, &stand_in, &["--repo", name])
            .assert()
            .code(1)
            .stdout_eq("")
            .stderr_eq(stderr);
    };
    refused(
        "site",
        "error: the Coordinator refused: there is no Repository named `site`\n",
    );
    let secret = registered.checkout.join(".env");
    fs::write(&secret, "").unwrap();
    refused(
        "brig",
        "error: the Coordinator refused: the checkout is not clean: ignored: .env\n",
    );
    fs::remove_file(secret).unwrap();
    let origin = |address| {
        git(
            &registered.checkout,
            ["remote", "set-url", "origin", address],
        )
    };
    origin("https://ada:hunter2@github.com/p-jackson/brig.git").unwrap();
    refused(
        "brig",
        "error: the Coordinator refused: the address of `origin` has a password or a token in it, \
         which a Worker could read: give `origin` an address without one\n",
    );
    origin(ON_GITHUB).unwrap();
    fs::remove_file(&registered.script).unwrap();
    refused(
        "brig",
        "error: the Coordinator refused: could not find the setup script [HOME]/setup: [..]\n",
    );
    assert!(!registered.checkout.join("newer").exists());
    assert_history(
        &registered.home,
        "[..]  socket  registered Repository brig at [HOME]/brig\n",
    );
}

#[test]
#[ignore = "needs `cargo xtask build`"]
fn a_repository_elsewhere_gets_no_token_and_a_failed_fetch_is_a_warning() {
    let more = ["--github-token-command", TOKEN_COMMAND];
    let registered = Registered::new(ELSEWHERE, &more).unwrap();
    fs::remove_dir_all(&registered.upstream).unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    let steps: Vec<_> = steps()
        .into_iter()
        .filter(|step| {
            !step.contains(&"--add") && !step.contains(&"secret") && !step.contains(&"-C")
        })
        .collect();
    expect(&stand_in, &steps).unwrap();
    let output = registered.add(&stand_in, &[]).code(0).stderr_eq(str![[r#"
warning: the Worker starts from what the checkout of brig holds already, because it could not be brought up to date: `git ls-remote` ended with exit status: 128: [..]
...
"#]]);
    let said = String::from_utf8_lossy(&output.get_output().stderr).into_owned();
    assert!(!said.contains("error:"), "{said}");
    assert_eq!(stand_in.calls().unwrap().len(), steps.len() + 1);
}

fn with_a_worker_and_an_edited_repository() -> Result<(Registered, u16)> {
    let registered = Registered::on_github()?;
    let stand_in = SbxStandIn::new()?;
    expect(&stand_in, &steps())?;
    let own_kits = ["--kit", "org/own:1", "--kit", "an own kit"];
    registered.add(&stand_in, &own_kits).code(0);
    let (port, _) = port_and_token(&stand_in.calls()?)?;
    let other = registered.home.path().join("other");
    write_script(&other, WRITES_WHAT_IT_WAS_TOLD)?;
    let stand_in = SbxStandIn::new()?;
    stand_in.expect(["ls"], &saying("brig-brig-1\n"))?;
    stand_in.expect(["secret", "rm"], &Answer::default())?;
    stand_in.expect(["secret", "set"], &Answer::default())?;
    registered
        .home
        .brig(["repo", "edit", "brig", "--kit", "org/node:2"])
        .args(["--setup", "other"])
        .args(["--github-token-command", "echo b"])
        .current_dir(registered.home.path())
        .envs(stand_in.environment())
        .assert()
        .code(0);
    git(&registered.checkout, ["update-ref", LEFT_BY_SBX, "HEAD"])?;
    Ok((registered, port))
}

#[test]
#[ignore = "needs `cargo xtask build`"]
fn a_recreated_worker_keeps_its_own_kits_and_takes_what_its_repository_has_now() {
    let (registered, port) = with_a_worker_and_an_edited_repository().unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    expect_removal(&stand_in).unwrap();
    expect(&stand_in, &steps()).unwrap();
    worker(&registered.home, &stand_in, &["recreate", "brig-1"])
        .code(0)
        .stdout_eq(str![[r#"
Made the Worker brig-1 in the Sandbox brig-brig-1
Next: brig worker open brig-1

"#]])
        .stderr_eq("Copying\n");
    let calls = stand_in.calls().unwrap();
    let (new_port, _) = port_and_token(&calls).unwrap();
    assert_ne!(new_port, port);
    assert!(TcpStream::connect(("127.0.0.1", port)).is_err());
    let made: Vec<_> = calls.iter().map(words).collect();
    let first: Vec<_> = made.iter().take(5).map(|words| &*words[0]).collect();
    assert_eq!(first, ["version", "ls", "rm", "ls", "create"]);
    let kits = made[4].iter().skip_while(|word| *word != "org/node:2");
    let kits: Vec<_> = kits.step_by(2).take(3).collect();
    assert_eq!(kits, ["org/node:2", "org/own:1", "an own kit"]);
    assert_eq!(made[6].last().unwrap(), "echo b");
    assert!(registered.home.path().join("other.told").exists());
    assert!(!registered.has_ref(LEFT_BY_SBX));
}

#[test]
#[ignore = "needs `cargo xtask build`"]
fn a_recreation_that_fails_says_which_step_and_that_the_worker_is_gone() {
    let (registered, port) = with_a_worker_and_an_edited_repository().unwrap();
    let home = &registered.home;
    let stand_in = SbxStandIn::new().unwrap();
    expect_removal(&stand_in).unwrap();
    expect(&stand_in, &steps()[..2]).unwrap();
    stand_in.expect(["policy"], &failing("no luck")).unwrap();
    expect_removal(&stand_in).unwrap();
    worker(home, &stand_in, &["recreate", "brig-1"])
        .code(1)
        .stdout_eq("")
        .stderr_eq(str![[r#"
error: the old Worker brig-1 is gone, and only `brig worker add --repo brig --name brig-1 --kit org/own:1 --kit 'an own kit'` makes it again: could not make the Worker brig-1: adding the network rule failed: `sbx policy` ended with exit status: 1: no luck

"#]]);
    assert!(TcpStream::connect(("127.0.0.1", port)).is_err());
    worker(home, &stand_in, &["list"]).code(0).stdout_eq("");
}

#[test]
#[ignore = "needs `cargo xtask build`"]
fn a_recreation_that_leaves_its_name_taken_is_run_again() {
    let (registered, _) = with_a_worker_and_an_edited_repository().unwrap();
    let recreate =
        |stand_in: &SbxStandIn| worker(&registered.home, stand_in, &["recreate", "brig-1"]);
    let stand_in = SbxStandIn::new().unwrap();
    expect_removal(&stand_in).unwrap();
    expect(&stand_in, &steps()[..2]).unwrap();
    stand_in.expect(["policy"], &failing("no luck")).unwrap();
    stand_in.expect(["ls"], &saying("brig-brig-1\n")).unwrap();
    stand_in.expect(["rm"], &failing("in use")).unwrap();
    recreate(&stand_in).code(1).stdout_eq("").stderr_eq(str![[r#"
warning: could not remove the Sandbox brig-brig-1: [..]
error: the old Worker brig-1 is gone, and `brig worker recreate brig-1` tries again to make a new one: could not make the Worker brig-1: adding the network rule failed: [..]

"#]]);
    let stand_in = SbxStandIn::new().unwrap();
    expect_removal(&stand_in).unwrap();
    expect(&stand_in, &steps()).unwrap();
    recreate(&stand_in).code(0);
}

#[test]
#[ignore = "needs `cargo xtask build`"]
fn a_worker_whose_kit_is_gone_is_not_removed() {
    let (registered, port) = with_a_worker_and_an_edited_repository().unwrap();
    let home = &registered.home;
    home.brig(["repo", "edit", "brig", "--kit", "./gone"])
        .current_dir(home.path())
        .assert()
        .code(0);
    let stand_in = SbxStandIn::new().unwrap();
    expect(&stand_in, &[]).unwrap();
    worker(home, &stand_in, &["recreate", "brig-1"])
        .code(1)
        .stdout_eq("")
        .stderr_eq("error: there is no kit at [HOME]/gone\n");
    TcpStream::connect(("127.0.0.1", port)).unwrap();
}

#[test]
#[ignore = "needs `cargo xtask build`"]
fn a_recreation_that_cannot_begin_or_is_cut_short_is_run_again() {
    let (registered, port) = with_a_worker_and_an_edited_repository().unwrap();
    let recreate =
        |stand_in: &SbxStandIn| worker(&registered.home, stand_in, &["recreate", "brig-1"]);
    let secret = registered.checkout.join(".env");
    fs::write(&secret, "").unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    expect(&stand_in, &[]).unwrap();
    recreate(&stand_in)
        .code(1)
        .stderr_eq("error: the Coordinator refused: the checkout is not clean: ignored: .env\n");
    TcpStream::connect(("127.0.0.1", port)).unwrap();
    fs::remove_file(secret).unwrap();

    expect(&stand_in, &[]).unwrap();
    stand_in.expect(["ls"], &saying("brig-brig-1\n")).unwrap();
    stand_in.expect(["rm"], &failing("in use")).unwrap();
    recreate(&stand_in).code(1).stdout_eq("").stderr_eq(str![[r#"
warning: could not remove the Sandbox brig-brig-1: [..]
error: the Worker brig-1 is removed, but not all that it left behind is: run `brig worker recreate brig-1` again to finish, which frees its name

"#]]);

    let stand_in = SbxStandIn::new().unwrap();
    expect_removal(&stand_in).unwrap();
    expect(&stand_in, &steps()).unwrap();
    recreate(&stand_in).code(0);
    let created = words(&stand_in.calls().unwrap()[4]);
    assert!(created.contains(&"org/own:1".to_owned()));
}
