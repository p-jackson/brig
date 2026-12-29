# Provisioning trial

Type: task
Status: resolved
Blocked by: 10

## Question

[Worker provisioning](10-worker-provisioning.md) rests on sbx behaviour that nobody has run. Create throwaway Sandboxes, check the facts below, record what happened, and remove them. The decisions in that ticket stand unless a check contradicts one; if one does, say which decision and what the fallback is.

Creating Sandboxes, storing secrets and adding network rules change sbx state on the Operator's machine, so the Operator approves the plan before it runs, as for [the sbx trial](15-sbx-trial.md). This ticket, [Wire protocol trial](21-wire-protocol-trial.md) and [GitHub hand-in trial](23-github-hand-in-trial.md) all need a throwaway Sandbox, so they may share a session.

Kits and skills:

- Whether Claude Code in a Sandbox created with `--skills off` loads a kit-bundled skill, so that `/brig-work` would be there in an interactive session.
- Whether `gh` loads an extension that a kit placed in `~/.local/share/gh/extensions/` at build time. If not, whether a kit install command (`gh extension install github/gh-stack`, pinned) works at creation under the default network policy and with the placeholder token.
- Several kits attached at once: two local kits standing in for Brig's, plus one standing in for a Repository's.
- A Sandbox with no workspace, created with kits and environment variables.

Secrets:

- Whether `sbx secret set github --sandbox <name> --command <command>` is accepted, when sbx runs the command, and whether the token it prints is injected. A command that prints a dummy value is enough to see the first two.
- Whether a global custom secret sets its environment variable in a Sandbox created afterwards.
- Whether the placeholder is swapped in the `Authorization` header over HTTPS, with two secrets for the same host that have different placeholders and variable names (the per-team Linear keys). A real read-only Linear key is needed only if the Operator supplies one; otherwise use a stand-in HTTPS endpoint.

Host settings and files:

- Whether `sbx run` from a shell with `SSH_AUTH_SOCK` set puts an SSH agent into a Sandbox that was created without one.
- `sbx cp` of a file into the clone path of a clone-mode Sandbox: where it lands, and its owner and mode.
- Whether the stock Claude image already has a user-level settings file, and whether an `attribution` block written into it at creation is honoured.
- Whether `sbx create` refuses clone mode from a secondary worktree, as documented.

Sessions and the loop, from [Sandbox reuse](16-sandbox-reuse.md):

- Whether `sbx run --name <sandbox> -- "/brig-work"` starts Claude Code with the kit-bundled skill as its first prompt, in an interactive session the Operator can type into. A stand-in skill is enough.
- Ending that session from the host by ending the `sbx run` process (try the gentlest signal first): whether Claude Code exits, whether the clone and any commits made are intact, and what is left on the terminal. If it cannot be done safely, the fallback is a supervisor inside the Sandbox, and Sandbox reuse reopens.
- Whether the Sandbox stops after the session ends and starts again for a second `sbx run` under the same parent process, and how long that takes.
- Whether a second session in the same Sandbox starts with an empty context, and whether `autoMemoryEnabled: false` in the Sandbox's user-level Claude settings keeps the memory directory unwritten and unread.

Not part of this trial: a push, a pull request, or anything that writes to GitHub or Linear. Reaching `origin` through the HTTPS rewrite is in GitHub hand-in trial.

## Answer

Run on 2026-12-28 against sbx v0.57.0 and Claude Code 2.1.358 inside the Sandbox, with two throwaway Sandboxes: `brig-prov-a` (claude, clone mode, three kits, no SSH agent) and `brig-prov-b` (claude, no workspace, two kits). Everything below was observed, not read. The kits and scripts are kept at [../prototypes/provisioning-trial/](../prototypes/provisioning-trial/).

**No decision in [Worker provisioning](10-worker-provisioning.md) is contradicted.** One mechanism in [Sandbox reuse](16-sandbox-reuse.md) is wrong and has a host-side replacement, so that ticket does not reopen: ending the `sbx run` process does not end a Session. Three gaps need a small decision each; they are listed at the end.

**Kits and skills**

- Three local kits attach at once. Each kit's binary, variable and skills landed, and the Repository kit's network rule was in force. Creation took 27 s, including the first builds and a new kit builder; the second Sandbox took 10 s from the cached builds.
- **Claude Code loads kit-bundled skills in a Sandbox created with `--skills off`.** `/brig-work` is in the slash menu and runs.
- **`gh` loads an extension that a kit placed at build time.** The kit's Dockerfile adds the pinned `gh-stack` v0.3.0 release binary (by URL with a checksum) and a hand-written `manifest.yml` under `~/.local/share/gh/extensions/gh-stack/`, owned by the agent. `gh extension list` shows `github/gh-stack v0.3.0` and `gh stack --help` works. The download happens in the kit builder, so creating a Worker makes no call to GitHub. The install-at-creation fallback was not needed and not run.
- A Sandbox with no workspace starts in an empty `/home/agent/workspace`, which is not a git repository, with the kits, skills and variables all in place. `/brig-work` typed by hand ran there.
- sbx puts its own 21 KB `~/.claude/CLAUDE.md` into every Sandbox. It tells the agent that when a push fails for lack of credentials it should ask the user to run `sbx secret set github --sandbox <name> -t "$(gh auth token)"`. Followed, that hands the Worker the Operator's full token in place of the Repository's.

**Secrets**

- **`sbx secret set github --sandbox <name> --command <command>` is accepted, and the token it prints is injected.** With a helper that printed the Operator's `gh auth token`, `gh api user` worked inside; `GH_TOKEN` inside stays the placeholder. The value never passes through the caller.
- sbx runs the command on the host, from the daemon, with `sh -c` in a fresh temporary directory and no terminal: once when the secret is stored, and once at the first request that needs it. The value is then cached (55 minutes by default). It is not run again for later requests, nor when the Sandbox stops and starts.
- **Storing the secret again does not replace the cached value.** After the helper was changed and the secret set again with `--force`, requests still carried the old value. Removing the secret and storing it again did replace it.
- A global custom secret sets its variable in Sandboxes created afterwards (both trial Sandboxes had both). A secret stored for a Sandbox that already exists does not, as in [the sbx trial](15-sbx-trial.md).
- **Two custom secrets for one host are swapped separately over HTTPS**, with no setting changed. Each placeholder, sent as the whole `Authorization` header, was accepted only where its own value was the right one. The simplest command made both: no `--placeholder` is needed for a second secret on the same host when the variable name differs.
- The proxy also rewrites the response: where the real value comes back in a body, the Sandbox sees the placeholder again. An echo endpoint therefore always shows the placeholder, which first looked like a failed swap. The check that settled it was an endpoint that answers 200 only for the right value.
- **The default policy denies `api.linear.app`** (HTTP 403 from inside). Nothing in Worker provisioning adds a rule for it.

**Host settings and files**

- **`sbx run` and `sbx exec` from a shell with `SSH_AUTH_SOCK` set put no agent into a Sandbox created without one.** The Claude process had no `SSH_*` variable and no agent socket existed inside. Forwarding is decided at creation only.
- `sbx cp` into the clone path lands in the clone. The host repo and the read-only source mount are untouched. The file keeps its numeric owner, group and mode from the host; here the host user and the agent are both uid 1000. A git-ignored file shows as ignored in the clone. The parent directory must exist, and `sbx cp` starts a stopped Sandbox.
- The stock image has `~/.claude/settings.json`, written by sbx at creation with its own hooks, status line and the permission bypass. Brig must merge into it, not replace it; `jq` is in the image.
- **The `attribution` block in that file is honoured.** A marker text appeared as a trailer on Claude's commit. With both texts empty, the Operator's case, the commit had no trailer.
- `sbx create --clone` from a secondary worktree is refused: "--clone is not supported when run from a Git worktree … run from the main repository instead".

**Starting a Session**

- **`sbx run --name <sandbox> -- "/brig-work"` runs the skill as the first prompt and leaves an interactive session open.** The arguments are passed on every `sbx run`, not only the one that creates the Sandbox.
- From `sbx run` to Claude's banner: 1.0 s with the Sandbox running, 3.6 s with it stopped. To the skill's answer: 4 to 5 s running, 7 s stopped.

**Ending a Session from the host**

| How | `sbx run` | Claude inside | Terminal afterwards |
| --- | --- | --- | --- |
| INT, TERM or HUP to the `sbx run` process | exits in about 20 ms (status 1; 129 for HUP) | **keeps running** | left on the alternate screen |
| `sbx exec <sandbox> pkill -TERM -x claude` | exits by itself about 1 s later, status 1 | exits (143), and the command it was running stops with it | `isig` left off; a stray terminal reply typed at the prompt |
| `sbx stop <sandbox>` | exits at once, status 1 | killed with everything else | left on the alternate screen |

- **Signalling `sbx run` only detaches the terminal.** Claude carried on with its turn for about 30 seconds, until the idle Sandbox stopped and killed it. When a new `sbx run` started inside those 30 seconds, two Claude processes ran in the same clone, and the old one finished its turn and wrote its file while the new Session was open. A closed pane is the same signal.
- Both other ways end the Session for certain. In every case the clone was intact: `git fsck` passed, and commits and uncommitted files were all there. A kill in the middle of a git command was not tried.
- `sbx run` exits with status 1 whichever way the Session is ended, so the status does not tell a deliberate end from a crash.
- Whoever ends a Session has to put the terminal back: restore the saved terminal modes, leave the alternate screen, and discard pending input.

**The loop**

- [A stand-in for `brig worker open --loop`](../prototypes/provisioning-trial/scripts/loop-standin.sh) ran three Sessions under one parent, each started with `/brig-work` and ended with `pkill` through `sbx exec`. After a 10-second wait the Sandbox was still running; after 45 seconds it had stopped, about 30 seconds after the Session ended, and the next `sbx run` started it again.
- `sbx stop` takes the `sandbox-<name>` git remote out of the host checkout until the next start.

**Context and memory**

- **A second Session starts with an empty context.** A codeword told to one Session was unknown to the next. Transcripts of earlier Sessions stay in `~/.claude/projects/`, and Claude prints a `--resume` hint on exit, but nothing reads them unless asked.
- With auto-memory at its default, as a control: "remember this" wrote a memory file, and the next Session knew the codeword from it.
- **With `autoMemoryEnabled: false` the memory is not read, but it can still be written.** A new Session did not know the stored codeword. Told to remember a new one, it found the memory directory by itself and wrote the files. The Session after that still knew nothing.

**Gaps that need a decision**

- **How a Session is ended**, for [Sandbox reuse](16-sandbox-reuse.md): `pkill` through `sbx exec`, or `sbx stop`. Either way `brig worker open` should end any Claude process left in the Sandbox before it starts a Session, since a closed pane leaves one running for up to 30 seconds. [The ADR](../../../docs/adr/0009-one-session-per-task-looped-from-the-host-side.md) now states the fact and leaves the choice open.
- **A network rule for `api.linear.app`**, for [Worker provisioning](10-worker-provisioning.md): added by the Operator once, globally, beside the key, or by `brig worker add` for each Sandbox.
- **Stale memory files**, for Sandbox reuse: leave them, since nothing reads them, or have `brig-worker` delete the memory directory when it resets the clone.

**Cleanup and what is left**

Both Sandboxes, the two global custom secrets, the kit builder, the temporary SSH agent, the tmux server and `~/.cache/brig-prov-trial/` are removed. `sbx ls`, `sbx secret ls` and `sbx policy ls` show only `brig-gh-trial` and what belongs to it ([GitHub hand-in trial](23-github-hand-in-trial.md), running in another session), plus the Operator's `anthropic` secret. No setting was changed. Left: the kit builder's volume, which was there before, and the images in sbx's cache. The global custom secrets existed for about 20 minutes, so `brig-gh-trial`, created in that time, carries the two `LINEAR_API_KEY_*` variables with placeholders that no longer mean anything.

**Not tested**

The install-at-creation fallback for `gh stack`; `gh` loading the extension without the `manifest.yml`; a secret command that fails at a refresh, and what the Worker then sees; a real Linear key and a call to Linear; `sbx cp` from a host user whose uid is not 1000; a Session ended in the middle of a git command; `/brig-review-interface` and the Repository kit's skill being run (they were listed, not called).

## Comments

- **From [herdr trial](24-herdr-trial.md).** Two facts that save time here. A Sandbox whose workspace sits under `/tmp/claude-<uid>/` (a Claude Code scratchpad) cannot start Claude Code: the clone's path leaves `/tmp/claude-<uid>` owned by root inside, and Claude refuses its temp directory. Keep the throwaway repo elsewhere, or pass `-e CLAUDE_CODE_TMPDIR=<dir>` to `sbx run`. And Claude is already signed in: sbx holds a global `anthropic` OAuth secret from the Operator's `/login`, so a new Sandbox starts Claude with no sign-in and no first-run screens.

### 2026-12-28: trial plan (approved by the Operator as written: global custom secrets, the real `gh auth token` for the injection check, the stand-in host for Linear)

Host state read before planning (nothing changed): sbx v0.57.0. One Sandbox exists, `brig-wire-trial`, which belongs to [Wire protocol trial](21-wire-protocol-trial.md) in another session and is not touched. One global `anthropic` secret (the Operator's sign-in). Policy: the default plus that Sandbox's two scoped rules. Settings all at their defaults. No kit builder Sandbox; its 10 GB volume from the sbx trial is still there. No `SSH_AUTH_SOCK` in this shell. `gh` has no extensions on the host. The default policy allows `github.com` and GitHub's release download hosts, and **denies `api.linear.app`**, `httpbin.org` and `postman-echo.com`.

**What gets created**

- In this repo, under `prototypes/provisioning-trial/`: three kits (stand-ins for `brig-worker` with two skills, for `gh stack` with the v0.3.0 release binary placed at build time, and for a Repository's own kit), the stand-in `brig-work` skill, and the scripts that drive the trial.
- In `~/.cache/brig-prov-trial/` (not the scratchpad, which breaks Claude Code in clone mode): a throwaway git repo with an SSH-form `origin` that is never contacted and one secondary worktree; a helper script for the secret command that logs each time sbx runs it; a temporary `ssh-agent` with a throwaway key registered nowhere; logs.
- In sbx:
  - `sbx-kit-builder`, made by the first kit build.
  - `brig-prov-a`: claude, clone mode on the throwaway repo, the three kits, `--skills off`, `-e BRIG_WORKER_TOKEN` and `-e BRIG_COORDINATOR_URL`, created with no `SSH_AUTH_SOCK`, `--memory 4g --cpus 2`.
  - `brig-prov-b`: claude, no workspace, two kits and the same variables.
  - A third Sandbox only if `sbx create --clone` from the secondary worktree is not refused; removed at once.
  - **Two global custom secrets** with dummy values for the stand-in host `httpbin.org`, with variables `LINEAR_API_KEY_ENG` and `LINEAR_API_KEY_OPS`. They are global because that is what Worker provisioning decided for Linear keys, and they are stored before the Sandboxes are created. Any Sandbox created on this machine while the trial runs gets the two variables.
  - Scoped to `brig-prov-a`: a `github` secret stored as a command, and a network rule for `httpbin.org:443`.
  - No setting is changed.
- Claude: about fifteen short prompts on the Operator's sign-in, in sessions run inside a private tmux server (`tmux -L brig-prov-trial`) so the screen can be read and keys sent. herdr is not involved.
- On GitHub: reads only. The kit build downloads the `gh-stack` v0.3.0 release binary, `gh extension install` is tried inside a Sandbox if the placed binary does not load, and `gh api user` is the proof of token injection. No push, no pull request, no call to Linear.

**Checks**

- A. Kits. Create `brig-prov-a` with three kits and `brig-prov-b` with two and no workspace. Where the stand-in binary, skills, variables and files land in each. `gh extension list` and `gh stack --help` with the binary placed at `~/.local/share/gh/extensions/gh-stack/` at build time; if `gh` does not load it, a kit `install` command running `gh extension install github/gh-stack --pin v0.3.0` at creation, with the placeholder token and the default policy.
- B. GitHub secret as a command. `sbx secret set github --sandbox brig-prov-a --command <helper>` with a helper that prints a dummy value: whether it is accepted, and when sbx runs it (at storing, at Sandbox start, per request, on the 55-minute refresh). Then the helper prints the output of `gh auth token`, and `gh api user` inside shows whether the value is injected. The secret is removed before any Claude session starts in that Sandbox.
- C. Custom secrets. Whether both variables are set in Sandboxes created after the secrets were stored. A request from inside to `https://httpbin.org/headers` with each placeholder in `Authorization`: which value comes back, and whether the two are kept apart. `httpbin.org` sees the two dummy values and nothing else.
- D. SSH agent. With a temporary agent in the host shell, `sbx run --name brig-prov-a` and `sbx exec`: whether `SSH_AUTH_SOCK` and a key appear inside the session, read from the Claude process's environment and with `ssh-add -l`.
- E. `sbx cp` into the clone path: where the file lands (the clone, the read-only source mount or the host repo), its owner and mode, and whether the host repo stays clean.
- F. Claude settings. Whether the stock image has `~/.claude/settings.json` and what is in it. Merge in an `attribution` block with a marker text and have Claude commit: the marker should be in the commit message. Then the Operator's real case, empty texts: no trailer.
- G. Worktree. `sbx create --clone` from the secondary worktree: refused or not, and the message.
- H. Starting with a skill. `sbx run --name brig-prov-a -- "/brig-work"`: whether the stand-in skill runs as the first prompt and the session stays open for typing.
- I. Ending a session from the host. Signal the `sbx run` process, gentlest first (INT, TERM, HUP, KILL last), once with Claude idle at its prompt and once in the middle of a long command. Each time: whether Claude Code inside is gone, whether the clone, its commits and uncommitted files are intact (`git fsck`, `git status`), and what state the terminal is left in.
- J. The loop. A stand-in for `brig worker open --loop` runs two `sbx run`s under one parent, with a wait shorter and then longer than the 30 seconds after which a Sandbox stops. Whether the Sandbox stops in between and how long the second start takes to a usable prompt.
- K. Context and memory. A codeword told to the first session and asked of the second. With auto-memory at its default, as a control: "remember this" writes a memory file and a seeded one is read. With `autoMemoryEnabled: false` in the user-level settings: neither happens.

**Cleanup**

`sbx rm --force` on the trial Sandboxes (removes their scoped secret, rule and git remote), `sbx secret rm` for the two global custom secrets, `sbx kit builder rm` (its volume stays as it was found), the temporary agent and the tmux server stopped, `~/.cache/brig-prov-trial/` deleted. Then compare `sbx ls`, `sbx secret ls`, `sbx policy ls` and the settings with the state above.

**Stop conditions**

Stop and report instead of working around it if: sbx asks for a Docker sign-in or a change to a global policy or setting; anything would touch `brig-wire-trial`; a check would need a write to GitHub or any call to Linear; or Claude inside a Sandbox asks for anything beyond the stand-in prompts.
