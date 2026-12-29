# sbx mechanics

Type: research
Status: resolved

## Question

What does sbx (v0.57.0, installed on this machine) actually give us for running Workers?

- **Kits**: the format, what a kit can add (files, startup commands, environment variables, credentials, network policies), how one is applied to a Sandbox, whether it can be a local directory or must come from a registry, and how stable the experimental feature is.
- **The `sbx skills` command**: what it does and how it relates to kits.
- **Clone / copy mode**: how a Sandbox gets its own copy of a repo, what the git state looks like inside, and how commits get back out to the host or to a remote.
- **Reaching the host**: how a process inside a Sandbox can call a service listening on the host, and what `sbx port` and network policies allow or block.
- **Credentials**: how sbx handles GitHub and Anthropic credentials, and whether the agent inside can read the raw secret or only use it.
- **Passing in a secret**: how a per-Sandbox value (a Worker token) could be delivered at creation time.
- **Identity**: whether a Sandbox has a name or id visible from inside and from the host.
- **Driving from the host**: what `sbx exec`, `sbx cp` and templates make possible.

## Answer

Full findings, with a source for every claim and a verified / inferred / not-found tag: [../research/sbx-mechanics.md](../research/sbx-mechanics.md). Nothing was tested inside a sandbox (read-only brief), so runtime behaviour is documentation-level.

- **Kits**: the current format is v3 (v1/v2 deprecated in 0.57.0): a directory with `<name>.yaml` (first line `# syntax=docker/sandbox-kit:3`) and an optional `<name>.dockerfile`. A `mixin` kit can add files and binaries (Dockerfile `COPY`), env vars (`ENV` or an arg with `env:`), install/startup hooks, credentials, network allowances and bundled Claude Code skills (`agent-skill@1`). Attach at creation only: `sbx create claude PATH --kit ./worker-kit` (repeatable; `--kit-arg`). A local directory works with no registry; sbx builds it at creation. `sbx kit add` to an existing sandbox is deprecated.
- **Stability**: every kit/skills/env command is marked experimental, and the last three releases each deprecated or broke something (v1/v2 formats, `kit add`, env-var settings, a kit credential CVE). Keep the kit thin and keep an `sbx cp` + `sbx exec` fallback.
- **`sbx skills`**: a single host-wide skills store, filled from git repos or the user's own `~/.claude/skills`, linked read-only into every sandbox. Wrong route for Worker skills; bundle them in the kit and create Workers with `--skills=off`.
- **Clone mode**: `sbx create --clone claude PATH`. Host repo is mounted read-only at `/run/sandbox/source` (untracked and ignored files included); the agent works in a private clone that inherits the host's remotes and checked-out ref, with no branch created. sbx does not sync: the host gets a `sandbox-<name>` git remote and runs `git fetch sandbox-<name>` (sandbox must be running; lost on `sbx rm`), or the agent pushes to `origin`.
- **Reaching the host**: use `http://host.docker.internal:PORT`. Blocked by default; the proxy maps it to `localhost`, so allow with `sbx policy allow network [--sandbox NAME] localhost:PORT`. `sbx port` only publishes sandbox ports to the host, not the reverse.
- **Credentials**: stored on the host and injected by the host proxy into matching HTTPS requests; the agent sees a placeholder, not the secret. `sbx secret set anthropic|github [--sandbox NAME]`. GitHub scopes are whatever token you store; sbx does not narrow them. Push-without-PR needs a fine-grained PAT (Contents: write, no Pull requests); HTTP method/path deny rules are a second layer.
- **SSH agent**: forwarding is on by default and the stock claude kit requests an unrestricted agent; `ssh.github.com:443` is allowed by the balanced preset. A Worker may be able to push as the user with no GitHub token at all.
- **Per-sandbox secret**: `sbx create -e KEY[=VALUE]` / `--env-file` (readable by the agent), `sbx exec -e`, `sbx cp`, or `sbx secret set-custom --sandbox NAME --host … --env …` (proxy-injected, agent never sees it; experimental). Not `--kit-arg`.
- **Identity**: name via `--name`; ID in `sbx ls --json`. Inside: `SANDBOX_NAME`, `SANDBOX_ID`, `WORKSPACE_DIR`, `IS_SANDBOX=1`, runtime-set but not proof of identity to the Coordinator.
- **Driving from the host**: `sbx exec` (auto-starts a stopped sandbox, foreground only, returns the command's exit code), `sbx cp` with absolute sandbox paths, `sbx template save` for filesystem snapshots (kit still supplies policy and credentials). Sandboxes auto-stop after the last session unless run with `sbx run -d`.
- **Isolation**: one microVM per sandbox with its own kernel and Docker Engine; default-deny egress through a host proxy; no access to host files outside mounts, the host Docker daemon, or other sandboxes.
- **Unsettled** (needs a throwaway sandbox): whether a stored `github` secret reaches a plain `claude` sandbox (the published claude kit declares only an `anthropic` credential), whether kit-level `localhost:PORT` rules work, whether `host-port@1` is supported, and the exact git state inside a clone.
