# sbx trial

Type: task
Status: resolved

## Question

The sbx research was read-only, so a dozen facts that later decisions lean on are documented but untested. Create one throwaway Sandbox on this machine, check each of them, record what happened, and remove the Sandbox.

Creating a Sandbox, adding a network policy rule and storing a secret all change sbx state on the Operator's machine, so the Operator approves the plan before it runs.

The full list is at the end of [the sbx findings](../research/sbx-mechanics.md). The ones decisions wait on:

- Whether a minimal v3 kit (a binary, a bundled skill, an env var, a network rule) validates, builds and lands where expected.
- Whether a process in the Sandbox can reach a service on a host port once `localhost:PORT` is allowed, and whether the rule really is limited to that port and that Sandbox.
- Whether the mapped host port capability in the kit spec works in this version.
- How a per-Sandbox secret behaves in each delivery route: a creation-time env var, and a proxy-injected custom secret over plain HTTP to the host.
- Whether creation-time env values are visible in `sbx inspect`.
- What the clone looks like inside (path, branch, remotes), and whether `git fetch sandbox-<name>` works from the host, including from a background process.
- Whether a stored GitHub secret reaches a plain Claude Sandbox, and whether a Worker can push over the forwarded SSH agent with no token stored.
- Whether opening a PR with `gh` goes through an endpoint that a path-based deny rule can block.
- How long a Sandbox stays up after its last session, and what its hostname is inside.

## Answer

Run on 2026-12-27 against sbx v0.57.0 with two throwaway Sandboxes: `trial-a` (claude, clone mode, a local kit, created with an SSH agent in the environment) and `trial-b` (plain claude, no workspace, no kit, no SSH agent) as the control. Everything below was observed, not read. The kit that worked is kept at [../research/sbx-trial-kit/](../research/sbx-trial-kit/). Claude Code itself was never started in either Sandbox.

**Kit**

- A minimal v3 mixin (a file at `/usr/local/bin/worker`, one bundled skill, one `ENV`, one `network-policy@1` rule) builds and attaches with `--kit <dir>`. The script was on `PATH`, the env var was set, and the descriptor was staged at `/usr/share/sandbox/kit/trial-kit/`.
- With `--skills off`, `~/.claude/skills/` held only the kit's skill, as a symlink to its path in the kit image. In `trial-b` the directory was empty. Whether Claude Code loads the skill was not tested.
- **`host-port@1` is not supported.** `sbx create` fails with "unsupported capability type com.docker.sandbox/host-port@1". `sbx kit validate` passes the same kit, so validation does not prove a kit can be attached.
- **A ZIP of a v3 kit is rejected** ("spec.yaml (or spec.yml) is required"): the ZIP route is for the old formats only.
- `sbx kit validate --offline` cannot check a v3 kit that has a Dockerfile ("no kit builder configured"). The daemon-backed form works and builds the kit.
- There is no Docker on this host, so the build ran in the `sbx-kit-builder` Sandbox, which sbx created on first use and left running (detached) with its own kit-scoped network rule and a 10 GB volume. First build, including creating the builder: 34 s. Later creates reused the cached build.
- Creation times: 29 s for `trial-a` (378.9 MB image download), 6 s for `trial-b`. No Docker sign-in was asked for.

**Reaching the host**

- A kit rule `localhost:47771` opened `http://host.docker.internal:47771` and nothing else. The port restriction held: 47772 and 47773 returned HTTP 403 "Approval required". The rule shows in `sbx policy check` as `Rule: kit:trial-a`.
- `sbx policy allow network --sandbox trial-a localhost:47772` then opened 47772 only, at once, with no restart.
- Both kinds of rule are limited to their Sandbox: from `trial-b` all three ports were refused.
- Through the HTTP proxy the host service sees `Host: localhost:<port>`; with the proxy bypassed (`curl --noproxy '*'`) the request still arrives, with `Host: host.docker.internal:<port>`. `127.0.0.1:<port>` inside the Sandbox does not reach the host.
- Every refused request leaves a pending approval (`sbx policy approval ls`), including stray ones the tools cause themselves. They vanish when the Sandbox is removed.

**Delivering a secret**

- **Creation-time env var** (`-e NAME`, value taken from the caller's environment): readable inside. It is absent from `sbx inspect` (text and JSON) but is stored in clear text on the host in `~/.local/state/sandboxes/sandboxes/sandboxd/runtimes/<name>.json` (mode 0640, directories 0750, owner only) and in the containerd task config. Both are gone after `sbx rm`.
- **Proxy-injected custom secret** (`sbx secret set-custom --sandbox <name> --host localhost --header Authorization --value-stdin`) works over plain HTTP to the host, with conditions:
  - the global setting `secret.allowPlaintextHTTP` must be `localhost`. At `none` the placeholder is passed through unchanged and the request still succeeds. The setting takes effect without a restart;
  - the secret must be bound to `--host localhost`. Bound to `host.docker.internal` it is never injected;
  - injection happens only on requests that go through the HTTP proxy. A request that bypasses it arrives carrying the placeholder;
  - the swap is made only in the named header, not in other headers or the URL, and on every `localhost` port the Sandbox may reach, not only the one intended;
  - for a Sandbox that already exists, the `--env` variable is not set inside, even after a stop and start. The Worker has to be given the placeholder some other way. Whether a secret stored before creation sets the variable was not tested.
- This host has no keychain, so sbx stores secrets "on disk, protected by file permissions".

**The clone**

- The clone is at the same absolute path as the host repo, which is also `WORKSPACE_DIR` and the starting directory. `main` was checked out as a normal branch tracking `origin/main`. The host's other local branches appear only as `origin/<branch>`.
- `origin` was inherited with its URL; a local-path remote was dropped. No `user.name` or `user.email` is set in the clone although the host has both, so a Worker must set an identity before committing.
- The host repo is at `/run/sandbox/source`, read-only, and an untracked, git-ignored `.env` in it was readable from inside.
- `git fetch sandbox-trial-a` on the host brought back every branch, from a detached process with no terminal and an almost empty environment. It works through an `uploadpack` setting that calls the `sbx` binary against the daemon socket. Each branch also lands under `refs/sandboxes/<name>/`, and those refs stay after `sbx rm` while the remote entry is removed.
- The clone survives a stop and start.

**GitHub**

- A stored `github` secret does reach a plain claude Sandbox; no extra mixin is needed. `GH_TOKEN` inside is always the placeholder `gho_sbxproxymanaged…`. With no secret stored, `gh` gets 401. After `sbx secret set github --sandbox trial-b`, `gh api user` worked at once in `trial-b` and still failed in `trial-a`.
- The token `gh auth token` supplies carries `gist, read:org, repo`: full access to every repository the Operator can reach.
- **SSH agent forwarding works end to end.** Created with `SSH_AUTH_SOCK` set, `trial-a` listed the agent's key and reached `ssh.github.com:443`, where GitHub answered "Permission denied (publickey)" for the unregistered throwaway key. A key GitHub knows would therefore authenticate and push, with no token stored. Port 22 is closed. `trial-b`, created without `SSH_AUTH_SOCK`, had no agent.
- `gh pr create` uses the GraphQL endpoint (see the second comment below), so a path rule cannot block it.
- No push and no PR were attempted.

**Lifetime and identity**

- A Sandbox stops about 30 seconds after its last `sbx exec` ends (it also stops that soon after `sbx create`). A command still running keeps it up: a 70-second `exec` held it, and fetches worked throughout.
- While it is stopped, `git fetch sandbox-<name>` fails (exit 128) and does not start it. `sbx exec` does start it: about 2.2 s cold, 1.1 s warm.
- The hostname inside is the Sandbox name (`uname -n`). There is no `/etc/hostname` and no `hostname` command. `SANDBOX_NAME`, `SANDBOX_ID` (a UUID) and the older `SANDBOX_VM_ID` are all set.

**Cleanup and what is left**

`sbx ls`, `sbx secret ls`, `sbx policy ls` and the settings match the snapshot taken before the trial. Left behind: the pulled images in sbx's cache (about 2.2 GB, all reclaimable), and the kit builder's retained volume (587 MB), which `sbx kit builder rm --force` did not delete; `sbx volume rm <name>` removes it and a new builder would otherwise reuse it.

**Not tested**

Claude Code loading the bundled skill; a real push over SSH or HTTPS; a custom secret stored before its Sandbox exists; how a Sandbox behaves with an interactive Claude session attached, as opposed to `sbx exec`.

## Comments

### 2026-12-27: trial plan (approved by the Operator and run; `host-port@1` was dropped from the kit after creation failed)

Host state read before planning (nothing changed): sbx v0.57.0, no Sandboxes, no stored secrets, default policy (`balanced`: 196 allow rules, default deny), `secret.allowPlaintextHTTP=none`, `ssh.agentForwardingEnabled=true`. No Docker on the host, so a kit build will create the `sbx-kit-builder` Sandbox. This session's shell has no `SSH_AUTH_SOCK`. `gh` is logged in with git over SSH. 31 GB RAM, 12 CPUs.

**What gets created**

- In the session scratchpad (outside this repo): a throwaway git repo with two commits and a fake `origin`; a kit directory (a shell script standing in for the Worker binary, one skill, one `ENV`, a `network-policy@1` rule, a `host-port@1` mapping); a small HTTP listener on `127.0.0.1` ports 47771 to 47774 that logs request headers; a temporary `ssh-agent` holding a throwaway key that is registered nowhere.
- In sbx: the claude image (pulled); `sbx-kit-builder`; `trial-a` (claude, clone mode, the kit, `--skills=off`, a dummy `-e TRIAL_TOKEN`, created with the temporary agent's `SSH_AUTH_SOCK`); `trial-b` (plain claude, no kit, the control). Both at `--memory 2g --cpus 2`. One policy rule scoped to `trial-a`. One custom secret with a dummy value scoped to `trial-a`. One `github` secret scoped to `trial-b`, sourced from `gh auth token`. The global setting `secret.allowPlaintextHTTP` set to `localhost` for the custom-secret check, then back to `none`.
- On GitHub: nothing. Read-only calls only (`gh api user`, `ssh -T`). No push, no PR.
- In this repo: only this ticket's answer. The `sandbox-<name>` remote lands in the throwaway repo, not here.

**Checks** (numbers are the open questions in the sbx findings)

- A. Kit (2, 3, 4, 5): `sbx kit validate --offline` on the directory and on a ZIP of it; create `trial-a`; record the build backend and time, and where the script, skill and env var land. If `host-port@1` makes creation fail, recreate without it and record that.
- B. Reaching the host (2, 3): from `trial-a`, request `host.docker.internal` on 47771 (kit rule), 47772 (after `sbx policy allow network --sandbox trial-a`), 47773 (no rule, expect a denial) and `127.0.0.1:47774` (`host-port@1`). The same requests from `trial-b`, all expected to be denied.
- C. Secrets (8, 9): whether `TRIAL_TOKEN` appears in `sbx inspect --json`. A custom secret via `sbx secret set-custom --sandbox trial-a`, tried with `--host localhost` and `--host host.docker.internal`: what the env var holds inside, and what header value the listener receives over plain HTTP.
- D. Clone (6): path, checked-out ref and remotes inside `trial-a`; commit on a new branch inside; `git fetch sandbox-trial-a` from the host in a detached process with no terminal; whether all branches come across.
- E. GitHub (1, 7): `gh api user` inside plain `trial-b` with the scoped `github` secret, and what `GH_TOKEN` looks like inside. In `trial-a`, `ssh-add -l` and `ssh -T -p 443 git@ssh.github.com` with the throwaway key: "Permission denied (publickey)" means the agent is forwarded and the route to GitHub is open, so a real key would push.
- F. Lifetime and hostname (11, 12): `hostname` inside; time from the last `sbx exec` ending to the Sandbox stopping; whether a running `sbx exec` keeps it and its remote alive.
- G. `gh pr create` transport (10): read from the `gh` source. No Sandbox needed.

**Cleanup**

`sbx rm --force trial-a trial-b` (removes their scoped rule, secrets and the git remote), `sbx kit builder rm`, setting back to `none`, listeners and the temporary agent stopped. Then compare `sbx ls`, `sbx secret ls`, `sbx policy ls` and the settings with the snapshot above. The pulled images stay in sbx's cache.

**Stop conditions**

If sbx asks for a Docker sign-in, if anything would change global policy or a global setting other than the one named, or if a setting change needs a daemon restart while Sandboxes other than the trial ones exist, stop and report instead of working around it.

### 2026-12-27: check G done ahead of the trial (no Sandbox needed)

`gh pr create` opens the pull request with a GraphQL `createPullRequest` mutation, not the REST route `POST /repos/{owner}/{repo}/pulls`. Read from the `gh` source on `trunk`:

- `api/queries_pr.go`, `CreatePullRequest`: the query is `mutation PullRequestCreate($input: CreatePullRequestInput!) { createPullRequest(input: $input) … }`, sent with `client.GraphQL(repo.RepoHost(), query, variables, &result)`. Labels, assignees, milestone and reviewers follow as further GraphQL mutations.
- `pkg/cmd/pr/create/create.go`, `submitPR`: `pr, err := api.CreatePullRequest(client, ctx.PRRefs.BaseRepo(), params)`.
- `internal/ghinstance/host.go`, `GraphQLEndpoint`: `https://api.<hostname>/graphql`, so `https://api.github.com/graphql` on github.com.

So a path-based deny on the REST pulls route does not stop `gh pr create`, and a deny on `/graphql` would stop nearly everything else `gh` does. The token's permissions are the control that works. Not read: the HTTP method in the `api` client (POST is assumed, as for any GraphQL call), and the reviewer and Projects helpers.
