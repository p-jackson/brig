# Worker provisioning

Type: grilling
Status: resolved
Blocked by: 01, 08, 15

## Question

How does a fresh Sandbox become a working Worker?

- What the kit contains, and how the Worker CLI and its skills get into the Sandbox for any project.
- How the Worker token and the Coordinator address are delivered.
- Whether the host CLI offers a thin wrapper that creates one Sandbox with everything in place, or the Operator runs sbx directly.
- Whether the host CLI and Worker CLI are one program or two.

Facts from the sbx research that bear on this:

- A kit is a local directory attached with `--kit` at creation only; it cannot be added to an existing Sandbox. No registry is needed.
- Skills should be bundled in the kit, not shipped through `sbx skills`, which links one host-wide store into every Sandbox.
- The Coordinator's port must be explicitly allowed in sbx network policy before a Worker can reach it.
- A kit that declares a credential stalls unattended creation until the Operator approves a binding.
- Kits, and everything around them, are experimental and changing in most weekly releases.

Facts from [the sbx trial](15-sbx-trial.md) that bear on this:

- The minimal kit works as a local directory; the one that was attached is at [../research/sbx-trial-kit/](../research/sbx-trial-kit/). A kit-bundled skill appears in `~/.claude/skills/`, and with `--skills off` it is the only one there. Whether Claude Code loads it was not tested.
- `host-port@1` is rejected at creation, so a network rule for `localhost:<port>` is the only route to the Coordinator. A kit rule does this with no separate `sbx policy` step, but it fixes the port in the kit.
- `sbx kit validate` passes kits that `sbx create` rejects, and a ZIP of a v3 kit is not accepted.
- With no Docker on the host, the first kit build creates a long-lived `sbx-kit-builder` Sandbox (34 s the first time; cached afterwards). Creating a Sandbox took 6 to 29 s.
- A Sandbox stops about 30 seconds after `sbx create` or its last `sbx exec`, and `sbx exec` restarts it in about 2 s. The clone survives.
- The clone is at the same absolute path as the host repo.

Facts from [the Task model](06-task-model.md) that bear on this:

- Repositories are registered with the Coordinator by the host side under a short name, and each Worker's Repository is recorded by the host side when the Worker is set up. A Worker is only handed Tasks for that Repository, or report Tasks that name none.

Facts from [Trust boundary and Worker auth](08-trust-boundary-and-worker-auth.md) that bear on this:

- The host side registers a Worker with the Coordinator, which mints a bearer token and assigns a port for that Worker alone ([ADR](../../../docs/adr/0002-worker-identified-by-token-and-port.md)). The Worker can read its token. So each Sandbox needs its own network rule for its own port, which a port fixed in the kit cannot give; `sbx policy allow network --sandbox` after creation can.
- A Sandbox is created from a clean checkout Brig keeps for each Repository, never from the Operator's working directory, because clone mode mounts the whole source directory, ignored files included. Where those checkouts live and how they are kept current is this ticket's to decide. The `sandbox-<name>` remotes land in them.
- A Worker is never created with a forwarded SSH agent. sbx forwards one whenever `SSH_AUTH_SOCK` is set in the creating shell, so a wrapper can guarantee this and a hand-run `sbx create` cannot.
- Removing a Worker is a host-side act that revokes its token, closes its port and releases any claim it holds. Tokens are never rotated: a suspect Worker is removed and a new one made.
- The host CLI talks to the Coordinator over a unix socket; a Worker reaches its port at `host.docker.internal`. That difference bears on whether the two CLIs are one program.

Facts from [Factory loop](07-factory-loop.md) that bear on this:

- The kit carries two skills: `brig-work` (the loop; `/brig-work` for one Task, `/brig-work loop` to keep going) and `brig-review-interface`. Code and security review are Claude Code's built-ins and need nothing installed.
- A Worker is an interactive Claude Code session in a host pane, started by the Operator, who then types the slash command. There is no headless mode in v1.
- Nothing is configured per Repository: the loop takes its instructions from the skill and from the repository's own agent instructions.
- A stack is made with `gh stack`, so the Sandbox needs it available ([gh stack](18-gh-stack.md)).

Facts from [External Tickets](13-external-tickets.md) that bear on this:

- A Worker reads its Task's Ticket from the tracker itself ([ADR](../../../docs/adr/0005-worker-reads-its-ticket-from-the-tracker.md)). For GitHub it uses the GitHub credentials it already holds. For Linear it needs a read-only key limited to the teams the Operator chooses, injected by the sbx proxy so the Worker cannot read the key. This ticket decides how that key reaches a Sandbox, whether it is one key or one per Worker, and what a Worker with no Linear key looks like.
- A Linear personal API key is sent as `Authorization: <key>` (no `Bearer`) to `api.linear.app`; Linear's read-only MCP server at `mcp.linear.app/mcp/readonly` takes the same key as a bearer token. Linear has no official CLI.
- `sbx secret set-custom --sandbox <name> --host <host> --header Authorization` injects over HTTPS with no global setting changed, but the command is experimental, and whether it can be stored before its Sandbox exists was not tested in the trial.
- A Worker that cannot read its Ticket says it is stuck and waits for the Operator.

## Answer

Settled with the Operator over six rounds. No new glossary term; **Repository** gained one sentence (a Worker is made for one Repository or for none). No new ADR: the GitHub token decision is recorded in [Workers push and open their own pull requests](../../../docs/adr/0007-workers-push-and-open-their-own-pull-requests.md).

[Getting work out](09-getting-work-out.md) was settled in a parallel session, and the two disagreed on the GitHub token and on Claude credit in commits. The Operator decided both afterwards, and this answer and that one now agree: one token per Repository, and credit follows the Operator's host setting.

### Making a Worker

- **Only through `brig worker add`.** There is no command to adopt a Sandbox the Operator made by hand, because only a wrapper can guarantee a clean checkout, no SSH agent and a network rule for the Worker's own port.
- **The host CLI does the work.** The `brig` process runs `git` and `sbx` itself to make and remove a Sandbox. The Coordinator never creates or removes one: it registers the Worker, mints the token and opens the port. The only git the Coordinator runs is the fetching Getting work out gave it.
- **Command.** `brig worker add [--repo <name>] [--name <worker>] [--kit <ref>]…`
- **Names.** The default Worker name is `<repository>-<n>`, or `research-<n>` with no Repository. The Sandbox is named `brig-<worker>`. One Worker is one Sandbox for life.
- **Steps, in order.**
  1. Check the Repository's checkout is clean, then fetch from `origin` and fast-forward its default branch.
  2. Register the Worker with the Coordinator, which returns its token and port.
  3. `sbx create` in clone mode with the kits, `--skills off` and the two environment variables. `SSH_AUTH_SOCK` is removed from the environment `sbx` runs in.
  4. Add the network rule `localhost:<port>`, scoped to that Sandbox.
  5. Set the Repository's GitHub token on the Sandbox.
  6. Set up git inside the Sandbox and copy in the two host settings (see "Copied from the host").
  7. Run the Repository's setup script, if it has one.
  8. Self-check inside the Sandbox: `brig-worker` reaches the Coordinator with its token, and no SSH agent is present.
- **Failure.** If any step fails, Brig removes the Sandbox and the registration and reports which step failed. A Worker that fails the self-check never exists as far as the Coordinator is concerned.

### Two programs

`brig` on the host and `brig-worker` in the Sandbox, built from one workspace and sharing the protocol types. They use different transports, a steered Worker gets a binary that holds only Worker operations, and the Sandbox is always Linux whatever the host is.

### Kits

- **The `brig-worker` kit** holds only what is identical for every Worker: the `brig-worker` binary and the two skills, `brig-work` and `brig-review-interface`. It declares no network rule, no credential and no token.
- **The `gh stack` kit** is separate and is attached to every Worker that has a Repository. It installs a pinned release binary when the kit is built, so making a Worker needs no call to GitHub. If `gh` will not load an extension placed that way, the kit runs the install command once at creation.
- **Where they live.** Both are built into the `brig` binary and written to `~/.local/share/brig/kits/<version>/` when first needed, so a given `brig` always makes Workers with its matching `brig-worker`. There is no kit path to configure.
- **A Repository's own kits.** A Repository is registered with zero or more kits (a local directory, git or OCI reference), for example Node and Playwright. Brig passes each to `sbx create` unread. A change applies to Workers created afterwards. `brig worker add --kit` adds more for one Worker.
- **Skills.** Workers are created with `--skills off`, so the only skills inside are the ones the kits bundle.
- **No kit-free path in v1.** Putting everything in place with `sbx cp` and `sbx exec` is the known fix if an sbx release breaks kits. It is not built.

### Repositories

- **The Operator clones.** `brig repo add <name> <path> [--kit <ref>]… [--setup <script>] [--github-token-command <command>]` registers a checkout the Operator made for Brig and does not work in. Any path is accepted; `~/.local/share/brig/repositories/` is the suggested place. Any git host and any remote URL form can be registered.
- **Clean, checked by Brig.** At registration and again before every Sandbox it creates, Brig refuses a checkout that has modified, untracked or ignored files, or that is a secondary worktree. This is how the clean-checkout rule from Trust boundary and Worker auth holds now that Brig does not make the checkout.
- **It is also Brig's checkout in Getting work out's sense.** The Coordinator keeps each Change's fetched commits there under hidden refs, and `brig review` adds a detached worktree in a separate directory. Neither dirties the working tree, so the clean check still passes.
- **Fetching from `origin`.** Only when a Worker is created: `brig worker add` fetches and fast-forwards the default branch with the Operator's own git credentials, and carries on with a warning if the fetch fails. Nothing fetches on a timer, because for this purpose the checkout only seeds a new Sandbox. A Worker updates its own clone.
- **`github.com` origins.** Whatever the URL form, Brig sets a git URL rewrite to HTTPS inside the Sandbox, so the Operator's checkout can keep an SSH remote and the Worker, which has no SSH agent, still reaches `origin`.
- **Other hosts.** A Repository whose `origin` is not on `github.com` takes report Tasks only in v1. The Coordinator refuses a pull-request Task for it when the Task is added. Its Workers hold no credential for it.
- **Setup script.** `--setup <script>` records a host-side program. `brig worker add` runs it on the host once per Worker, with the Worker name, Sandbox name, Repository name and clone path as environment variables. It uses `sbx cp` and `sbx exec` itself, typically to copy in files that a fresh clone lacks. A non-zero exit fails the whole `worker add`. Brig ships none and does not look at what it copies.
- **The script lives outside every registered checkout**, and `brig repo add` refuses a path inside one. Otherwise a Worker could change it in a pull request and Brig would later run Worker-written code on the host.
- **What the script weakens, on purpose.** The clean checkout keeps ignored files such as `.env` out of a Sandbox by accident. Whatever the script copies is readable by the Worker and can leave through anything the Worker can reach. That is the Operator's deliberate choice per Repository.

### A Worker with no Repository

`brig worker add` with no `--repo` makes a Sandbox with no workspace mounted, no GitHub token and no `gh stack` kit. It is only ever handed report Tasks that name no Repository. It takes kits only from `--kit` and has no setup script.

### Token and address

Environment variables set at creation: `BRIG_WORKER_TOKEN`, passed by name so the value never appears on a command line, and `BRIG_COORDINATOR_URL=http://host.docker.internal:<port>`. They are fixed for the Sandbox's life, which fits tokens that are never rotated. The network rule for the port is added after creation and scoped to the Sandbox.

### Credentials

- **GitHub: one token per Repository.** The Operator creates it once per Repository, not per Worker; what it may do is set out in [Getting work out](09-getting-work-out.md). The Repository is registered with a command that prints the token, for example a password-manager lookup. `brig worker add` sets it on each new Sandbox of that Repository, scoped to that Sandbox, never globally. Brig stores the command and never the token; where sbx allows, it hands the command to sbx so the value does not pass through Brig at all. A Repository with no command gets Workers with no GitHub token.
- **A global GitHub secret is not Brig's doing.** If the Operator has one stored in sbx, it reaches every Sandbox on the machine whatever Brig sets. The limit to one Repository holds only while none is stored.
- **Linear: one read-only key per team**, stored by the Operator as a global sbx custom secret for `api.linear.app` with the environment variable `LINEAR_API_KEY_<TEAM>`. Brig does not touch these. For `ENG-123` the Worker sends the placeholder held in `LINEAR_API_KEY_ENG` in the `Authorization` header of a plain GraphQL request. No Linear MCP server is set up in v1. If the variable is not set, the Worker says it is stuck. `brig task add` warns when sbx has no secret with the matching variable name.
- **Claude.** Whatever sign-in the Operator has set up in sbx. Brig does nothing about it and checks nothing.

### Copied from the host

Read once at creation; a later change on the host reaches only Workers made afterwards.

- Git's `user.name` and `user.email`, so commits are authored by the Operator.
- The `attribution` block from the Operator's `~/.claude/settings.json`, merged into the Sandbox's user-level Claude settings (not the repository's, which would dirty the clone). On this machine both its texts are empty, meaning no Claude credit on commits or pull requests.
- Nothing else from the host's Claude settings: no hooks, model or permissions.

### Opening, removing, listing

- **`brig worker add`** only creates, and prints the next command.
- **`brig worker open <name>`** runs the interactive session in the current pane, without `SSH_AUTH_SOCK`. The Operator then types `/brig-work`. Running `sbx run` by hand is not the supported route until the trial shows it does not forward an SSH agent.
- **`brig worker remove <name>`** acts in the Coordinator first (revoke the token, close the port, release the claim), then removes the Sandbox, which takes its scoped GitHub secret and network rule with it, and deletes the refs sbx leaves behind for it. It refuses when the Worker holds a Task unless given `--force`, because unpushed work in the clone is lost. It succeeds if the Sandbox is already gone.
- **`brig worker list`** shows each Worker with its Repository, its Task, its `brig-worker` version and its Sandbox's state from sbx, and flags a Sandbox that is missing. Nothing is cleaned up automatically.

### Upgrades and sbx drift

- **No in-place update in v1.** Kits attach only at creation, so after `brig` is upgraded existing Workers keep the old `brig-worker` and skills. The protocol carries a version. The Coordinator refuses a Worker whose version it does not support, with a message telling it to report that it must be recreated. The fix is remove and add.
- **sbx version.** `brig worker add` warns, but does not refuse, when the installed sbx is not the version Brig was tested against.

### Resources

No CPU or memory settings in v1. Brig passes nothing and sbx's defaults apply (every host CPU and half the host's memory per Sandbox). Overcommitting is acceptable, and the Operator manages load by choosing how many Workers exist.

### Looked up during this ticket

- `sbx secret set` and `sbx secret set-custom` (v0.57.0 help): secrets are global by default; `--sandbox` scopes one. A secret can be stored as a command that prints its value (`--command`). Several custom secrets may share a host, each with its own placeholder and environment variable, and the proxy swaps a placeholder only in the named header.
- `gh extension install github/gh-stack` downloads a release binary into the user's `~/.local/share/gh/extensions/`. A kit can place it at build time, or run install commands once at creation as root before the agent starts. Nobody has checked that `gh` loads an extension placed by a kit.
- The Operator's `~/.claude/settings.json` has `attribution` with empty `commit` and `pr` texts. Git has a name and an email and no commit signing. sbx does not import host `~/.claude` settings into a Sandbox.

### Considered and dropped

- Adopting a Sandbox made by hand: it cannot be shown to have a clean checkout and no SSH agent.
- One binary for host and Worker: it would put host-side commands inside the Sandbox.
- No kit at all, only `sbx cp` and `sbx exec`: stable commands and able to update a running Worker, but untried, and the trial proved a kit works.
- `gh stack` inside the `brig-worker` kit: the Operator wants it as its own kit.
- The token as a file copied in after creation: more steps for nothing, since the token is never rotated.
- Brig cloning each Repository over HTTPS from GitHub: not every repository is on GitHub or uses HTTPS, so the Operator clones.
- A periodic fetch from `origin`: for making Workers the checkout only seeds new Sandboxes.
- An sbx template per Repository: kits are enough.
- One GitHub token for everything, stored globally in sbx, with Brig touching no credential: chosen in round two, when a token per Repository was taken to mean a token per Worker, and recorded for a while as an ADR. Dropped once Getting work out showed the token's reach is the only control on a steered Worker: a global token lets a Worker made for one Repository push to every other.
- One Linear key for the whole of Brig: the Operator wants one per team.
- A declared list of files to copy in place of a setup script: a script covers more.
- CPU and memory defaults in configuration: not a priority.

### Passed to other tickets

- **[Provisioning trial](22-provisioning-trial.md)** (new): the sbx behaviour these decisions rest on that nobody has run. The decisions stand unless the trial contradicts one.
- **[Getting work out](09-getting-work-out.md)** (resolved in parallel, comment added): a token per Repository stands, named as a command at registration; Claude credit follows the host setting; `github.com` origins are rewritten to HTTPS inside the Sandbox; other hosts take report Tasks only.
- **[GitHub hand-in trial](23-github-hand-in-trial.md)**: the URL rewrite is the form to try first for the push.
- **[Sandbox reuse](16-sandbox-reuse.md)**: files the setup script copies in are usually git-ignored and arrive only at creation; a Worker with no Repository has no clone; there is no in-place update of `brig-worker` or the skills.
- **[herdr integration](12-herdr-integration.md)**: `brig worker open` is the one supported way a Worker's pane starts.
- **[Engineering baseline](14-engineering-baseline.md)**: two binaries with `brig-worker` and both kits built into `brig`; a protocol version; the sbx version Brig is tested against.
- **[Board](11-board.md)**: a Worker's Sandbox state is known only to the host CLI, which asks sbx.
- **[Task model](06-task-model.md)**, **[Trust boundary and Worker auth](08-trust-boundary-and-worker-auth.md)**, **[External Tickets](13-external-tickets.md)** (resolved, comments added).
- **The Coordinator's interface** (map, not yet specified): registering a Worker returns its token and port; a Repository records its path, kits, setup script, token command and whether its `origin` is on `github.com`; a pull-request Task for a Repository elsewhere is refused; a Worker may have no Repository; a Worker's protocol version is checked.
- **The host CLI and the Lead's skills** (map, not yet specified): `brig repo add`, and `brig worker add`, `open`, `remove` and `list`; the Linear warning on `brig task add`.

## Comments

- **From [Getting work out](09-getting-work-out.md)**, resolved in a parallel session. Four things bear on this answer; the answer above has since taken all four in.
  - **The Coordinator does run git.** "The Coordinator never runs `git` or `sbx`" holds for making a Worker. But whenever a Stage move reports a commit id the Coordinator fetches that commit from the Sandbox into the Repository's registered checkout, lists the paths it changed, and later deletes the refs. Nobody is at the host CLI when a Stage move arrives. Git's fetch from a Sandbox calls the `sbx` binary.
  - **The registered checkout holds more than a seed.** Fetched commits sit in it under hidden refs (for example `refs/brig/<task>/<change>`), and `brig review <task>` adds a detached worktree in a separate directory. Neither dirties the working tree, so the clean check before creating a Sandbox still passes. "Brig fetches into it only when a Worker is created" is true of `origin`, not of Sandboxes.
  - **`brig worker remove`** also deletes the refs sbx leaves behind for the Sandbox (`refs/sandboxes/<name>/`).
  - **What a Repository's GitHub token may do.** Workers push and open their own pull requests ([ADR](../../../docs/adr/0007-workers-push-and-open-their-own-pull-requests.md)), so the token needs write access and is the only control on what a steered Worker can reach. It is a fine-grained token limited to the one Repository: contents and pull requests write, issues read, no Workflows permission. (This line first described one token for everything; the Operator then decided for one per Repository.) Clone mode, which this answer uses, is now recorded as a decision ([ADR](../../../docs/adr/0008-workers-run-in-clone-mode.md)).
- **From [herdr integration](12-herdr-integration.md).** `brig worker open` gains two things when it runs inside a herdr pane (`HERDR_PANE_ID` is set): it starts `sbx` with `HERDR_AGENT=claude`, so herdr reads Claude's screen through the pane, and it makes one herdr call that names the row after the Worker. It never reports a state to herdr. Outside herdr it does neither, and a herdr failure never stops the session from opening. [herdr trial](24-herdr-trial.md) checks both.
- **From [Sandbox reuse](16-sandbox-reuse.md).** `brig worker open <name> --loop` is added: a host-side loop that starts a new Session for each Task and ends it when the Worker no longer holds one ([ADR](../../../docs/adr/0009-one-session-per-task-looped-from-the-host-side.md)). `brig worker recreate <name>` is added: remove and add again with the same name, Repository and kits, refused while a Task is held unless forced. `brig worker add` also switches Claude Code's auto-memory off in the Sandbox's user-level settings. Nothing but the protocol-version refusal forces a fresh Sandbox, and the reset between Tasks never deletes git-ignored files, so what the setup script copied in stays.
- **From [herdr trial](24-herdr-trial.md).** Two things for `brig worker open`. Inside a herdr pane the naming call is `herdr pane report-metadata <pane> --source brig --display-agent <worker>`, made before `sbx` starts and cleared when the command exits; the hint goes on the `sbx` child only, and `brig` may stay running above it. And a fact this ticket does not cover: Claude Code's own sign-in. After one `/login` inside any Sandbox, sbx holds a global `anthropic` secret ("oauth configured") that outlives that Sandbox and signs in every other Sandbox on the machine, with no first-run screens. So a Worker needs no Anthropic credential of its own once the Operator has signed in once, and there is no per-Worker limit on it.
- **From [Provisioning trial](22-provisioning-trial.md).** Every sbx fact this answer rests on was run, and no decision here is contradicted. What it adds:
  - The `gh stack` kit works as decided: the pinned release binary placed at build time, with a `manifest.yml` beside it, is loaded by `gh`. The install-at-creation fallback is not needed.
  - The GitHub token command can be handed to sbx (`sbx secret set github --sandbox <name> --command …`), so the value never passes through Brig. sbx runs it from its daemon, at storing and at first use, then caches the value for 55 minutes. Storing it again does not replace the cached value; removing and storing does.
  - The Sandbox's user-level Claude settings file already exists, with sbx's own hooks and permission settings, so the `attribution` block and the auto-memory switch are merged into it. Both are honoured.
  - `sbx run` by hand from a shell with `SSH_AUTH_SOCK` set does not forward an agent into a Sandbox created without one, so the reason given for `brig worker open` being the only supported route no longer holds on that count.
  - **Open: `api.linear.app` is denied by sbx's default policy.** The per-team keys work as decided (two secrets for one host are swapped separately), but a Worker cannot reach Linear until a network rule exists. Either the Operator adds one globally beside the key, or `brig worker add` adds one for each Sandbox.
  - A custom secret's variable reaches only Sandboxes created after it was stored, so a new team's key needs Workers made afterwards or recreated.
  - sbx's own `~/.claude/CLAUDE.md` in every Sandbox tells the agent, on a push that fails for lack of credentials, to ask the user to store their `gh auth token` for the Sandbox. The `brig-work` skill should tell a Worker to say it is stuck instead.
- **From [GitHub hand-in trial](23-github-hand-in-trial.md)**, run on 2026-12-28. git in the Sandbox needs no credential helper: with the URL rewrite set and a token stored, the proxy adds the credential to git's requests. A token with too few permissions fails misleadingly: without Contents, both fetch and push say "Write access to repository not granted", and `gh api repos/…` still reports `push: true`. So the self-check in `brig worker add` should try a read of `origin` and say what the token lacks. Editing a fine-grained token's permissions takes effect at once with nothing stored again. `gh extension install github/gh-stack --pin v0.3.0` works inside a running Sandbox with such a token, as the fallback to the kit. `rerere.enabled` should be set when the Worker is made, because Claude Code's Bash tool gives `gh stack` no terminal and its question about rerere is skipped silently. Pushed commits are unsigned.
- **From [Engineering baseline](14-engineering-baseline.md).** One change: the directory the kits are written to under `~/.local/share/brig/` is named by a hash of their content, not by version, because a rebuilt development `brig` with the same version would otherwise reuse a stale kit. `brig` embeds `brig-worker` only when built by `cargo xtask build`; a plain `cargo build` has none, and `brig worker add` then refuses with a message naming the right command. `brig-worker` is built for the host's architecture (`x86_64-unknown-linux-musl`, or `aarch64-unknown-linux-musl` on a Mac). The protocol version lives in the `brig-proto` crate.
- **From [Provisioning leftovers](26-provisioning-leftovers.md).** The open point on Linear is settled, with two additions.
  - **The Operator adds the rule for `api.linear.app` once, globally** (`sbx policy allow network api.linear.app:443`), beside the keys. Brig never changes sbx's global policy. `brig task add` warns for a Linear Ticket in a second case too: sbx's policy does not allow `api.linear.app`.
  - `brig worker add` sets `rerere.enabled` in the Sandbox's global git config, beside the HTTPS rewrite.
  - `brig worker open` holds a lock for its Worker and refuses a second open. Before a Session it ends anything left running in the Sandbox, and it does the same on its way out when a signal ends it. How a Session is ended is in that ticket.
- **From [Usage accounting](29-usage-accounting.md).** `brig worker add` writes five more values into the `env` block of the Sandbox's user-level Claude settings file, which it already merges into: `CLAUDE_CODE_ENABLE_TELEMETRY=1`, `OTEL_LOGS_EXPORTER=otlp`, `OTEL_EXPORTER_OTLP_PROTOCOL=grpc`, `OTEL_EXPORTER_OTLP_ENDPOINT` with the Worker's Coordinator address, and `OTEL_EXPORTER_OTLP_HEADERS` with the Worker's token. So the token now sits in that file as well as in the environment. The `brig-worker` kit gains nothing, and the self-check does not test the export. The Coordinator records each Worker's `brig-worker` version and kit hash, and notes them at every claim. Rests on [Usage export trial](30-usage-export-trial.md).
- **From [Usage export trial](30-usage-export-trial.md).** The five values work as written, with the header value in the form `authorization=Bearer <token>`. A change to the block takes effect at the next Session with no new Sandbox, so a replaced token needs only the file rewritten. The stock settings file has no `env` block. One thing seen along the way: `/effort high` typed in a Session writes `modelSettings.<model>.effortLevel` into the same file as a default for later Sessions, so the file Brig merges into can change under it.
- **From [Coordinator interface: Worker half](31-coordinator-interface-worker-half.md).** The self-check's call is `Hello`. The protocol version travels with every call and is checked straight after the token. The `brig-worker` version and kit hash are what `brig worker add` recorded, never the Worker's report. `brig worker add` writes one more thing into the Sandbox's Claude settings file: a `PostToolUse` hook that runs `brig-worker check-in`, which calls the Coordinator at most once every 5 minutes. Rests on [Hook trial](36-hook-trial.md).
- **From [Coordinator interface: host half](32-coordinator-interface-host-half.md).** Registration makes a Worker pending: it answers only `Hello`, is handed no Task and is not shown as free. `brig worker add` makes a second call after the self-check passes, and a pending Worker left by a killed `brig worker add` is cleared by `brig worker remove`. The clean check and the reading of `origin` are one Coordinator call, used at registration and before each Sandbox. A Repository's fields can be edited, and it can be removed only when no Worker is made for it and no unfinished Task names it. A removed Worker's record is kept and its name is free again.

### 2026-12-29: from Interface limits and refusals

From [Interface limits and refusals](33-interface-limits-and-refusals.md). A Worker's port is the lowest free one in a range from configuration (`worker_ports`, `24800-24999` by default, or `os` in tests), stored for the Worker's life and free again when the Worker is removed. A stored port that is taken when the Coordinator starts does not stop it; the Worker shows as "port taken". The names of Workers and Repositories are 1 to 48 bytes of lower-case letters, digits and `-`, starting with a letter.

From [Host CLI and the Lead's skills](34-host-cli-and-lead-skills.md). Four things. `brig worker add` writes the check-in hook under both `PostToolUse` and `PostToolUseFailure`, with no matcher and a 5-second limit, keeping sbx's own hooks. `brig repo refresh-token <name>` removes and stores again the GitHub secret of every Worker of a Repository, and `brig repo edit` runs the same step when the token command changes. `brig worker open` without `--loop` starts no Session when its Worker has nothing to do. The Coordinator is started with `brig coordinator run`, in the foreground, and no command starts it by itself.

### 2026-12-29: from Account reach into Workers

From [Account reach into Workers](38-account-reach-into-workers.md). `brig worker add` does not change: it writes no setting and adds no network rule about the Operator's Claude account, and the self-check proves nothing about it. "Brig does nothing about it and checks nothing" covers the whole account. One statement above is corrected: with `--skills off` the kits' skills are the only ones in a new Sandbox, but the account's skills are downloaded when the first Session opens ([Account reach trial](37-account-reach-trial.md)), and they stay.

- **From [Spec open points](39-spec-open-points.md)**, settled on 2026-12-29. The self-check reads `origin`. For a Repository on `github.com` that has a token, step 8 also runs `git ls-remote origin HEAD` inside the Sandbox; a failure fails the step with git's output and the permissions the token needs. It tests no write.
