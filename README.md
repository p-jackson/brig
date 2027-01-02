# Brig

Brig lets you hand software tasks to coding agents that you don't have to trust, and keeps you in charge of what gets merged.

Each agent is a [Claude Code](https://claude.com/product/claude-code) session locked in its own [Docker sandbox](https://docs.docker.com/ai/sandboxes/). Brig runs on your machine, holds the list of tasks, gives them out one at a time, and tells you when something needs your attention. It's built for one person on one computer: there's no hosted service and there are no accounts to create.

> [!NOTE]
> **Brig doesn't do anything useful yet.** The design is finished and the building has just started. What's here today is the project skeleton, its checks, and a Coordinator (the part that will hold the tasks) that you can start with `brig coordinator run`, ask after with `brig status` or on a nearly empty web page that `brig board` opens, and give projects, repositories and tasks to with `brig project add`, `brig repo add` and `brig task add`. `brig worker add` makes the sandbox an agent will work in, and `brig worker open` starts the agent in it, once or, with `--loop`, afresh for each task, but the agent doesn't have the instructions it works by yet, so nothing works on those tasks. If you'd like to see where it's going, read on; if you're looking for something to install, come back later.

## Why

Coding agents are most useful when you let them get on with it, and that's also when they're most worrying. An agent that reads the web and your issue tracker can be talked into things by what it reads. Watching every command it runs doesn't scale past one agent, and giving it free run of your laptop isn't a great alternative.

Brig takes the view that the agent may well misbehave, and arranges things so that it matters less when it does.

## How it will work

1. You plan some work, on your own or with an agent you do trust, and add it to Brig as tasks.
2. A sandboxed agent picks up a task, makes the change in its own private clone, runs the project's checks and reviews its own work.
3. If the change looks routine, the agent opens a draft pull request. If it's risky, touches something sensitive like access control, or involves a choice you should make, Brig asks you to look first.
4. You read the change and approve it, send it back with feedback, or reject it, on a web page that Brig serves on your own machine.
5. The agent moves on to its next task.

Brig never merges anything. That part is always yours.

## What it does and doesn't protect you from

Agents work on a private clone, so nothing they write lands in your own checkout. Each one is identified separately and can only change the task it's working on. Each repository gets its own GitHub token, so an agent can only reach the repository it was made for. You approve changes on the web page and nowhere else, so there's no command an agent could be tricked into running to approve one for you.

There are limits, and it's better to know them up front:

- Brig relies on Docker's sandbox to contain the agent. A hole in the sandbox is a hole in Brig.
- "Ask me first" is a rule that a well-behaved agent follows. Agents hold a GitHub token and push their own branches, so one that has gone wrong could open a pull request without asking. It's your review before merging that counts.
- An agent's report that its checks passed is only its word. Your CI is the first independent opinion.

## Building it

You'll need [rustup](https://rustup.rs) and a C and C++ compiler, on Linux (x86_64) or an Apple Silicon Mac. So far it has only been tried on Linux.

```sh
git clone https://github.com/p-jackson/brig.git
cd brig
cargo xtask ci
```

That runs every check the project has except fuzzing, which runs once a week on GitHub and by hand with `cargo xtask fuzz`: formatting, comments, lints, spelling, dependency checks, tests, and a build of the program as you would install it. The first run takes several minutes because it builds some tools of its own, which stay inside the repository. After that it takes a few minutes. It adds Rust's Linux musl target to your toolchain, for the program that runs in the sandbox.

## Installing it

```sh
cargo xtask install
```

There's little reason to yet, but this is how. It builds a single `brig` program, copies it to `~/.local/bin/brig` and writes two [skills](https://code.claude.com/docs/en/skills) for your own Claude Code sessions to `~/.claude/skills/brig/` and `~/.claude/skills/brig-plan/`, replacing any that are there. They tell Claude Code which `brig` commands it may run by itself, which only when you say so and which never, and how to plan tasks with you. Make sure `~/.local/bin` is on your `PATH`.

Then run `brig coordinator run` in a terminal on your desktop and leave it running. `brig board` opens the web page in your browser, and `brig board sign-out` signs every browser out of it. Brig raises a desktop notification when work waits for your review, when an agent says it is stuck or goes quiet, and when something calls Brig as an agent without that agent's token. Run `brig alert test` to check that one reaches you. It uses `notify-send` on Linux and `osascript` on a Mac, and `alert_command` in `~/.config/brig/config.toml` changes that or, set to `[]`, turns it off. If your desktop shows `&lt;` where a title has `<`, its notifications don't understand markup: point `alert_command` at a script of your own that calls `notify-send`, and it gets the text as it is. Run `cargo xtask install` again to upgrade, and restart the Coordinator afterwards.

## Finding your way around

- [`crates/`](crates) holds the code, which is all Rust.
- [`GLOSSARY.md`](GLOSSARY.md) explains the words the project uses, such as Worker, Task and Verdict.
- [`docs/adr/`](docs/adr) records the decisions that would be hard to reverse, and why they were made.
- [`.scratch/v1-spec/spec.md`](.scratch/v1-spec/spec.md) is the full design for the first version. It's long and detailed.
- [`.scratch/v1-build/issues/`](.scratch/v1-build/issues) holds the first sixteen tickets for building it. The rest of the to-do list is the repository's [issues](https://github.com/p-jackson/brig/issues).

## Licence

Brig is free software under the [GNU General Public License, version 3](LICENSE).
