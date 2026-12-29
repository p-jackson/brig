# sbx mechanics (v0.57.0): what Docker Sandboxes gives us for running Workers

Research for [issue 01](../issues/01-sbx-mechanics.md). Date: 2026-12-27.

## How to read this

Every claim carries a tag:

- **[help]** stated by `sbx … --help` on the installed binary (`/home/philip/.docker/sbx/bin/sbx`, `v0.57.0 9d19048e`, released 2026-12-16). The command is named.
- **[run]** observed by running a read-only command on this machine (the command is named).
- **[doc]** stated in the official Docker docs (URL given).
- **[spec]** stated in the official kit specification repo `docker/sandbox-kit-spec`, tag `v3.0.0-m.13` (the tag the Docker docs cite).
- **[reg]** read from public registry metadata of a published kit (manifest annotation `vnd.docker.sandbox.kit.descriptor`).
- **[inferred]** my reasoning from the above; not stated by a source.
- **[not found]** looked for, not documented.

**Nothing here was tested empirically inside a sandbox.** The brief forbade creating sandboxes, kits, policies or secrets, so runtime behaviour is documentation-level. Items that need a five-minute experiment are collected at the end.

The docs have moved: the old `https://docs.docker.com/ai/sandboxes/` tree now lives under `https://docs.docker.com/sandboxes/` (concepts), `https://docs.docker.com/sandboxes-cli/` (CLI), `https://docs.docker.com/ai-governance/` (policy) and `https://docs.docker.com/sandboxes-api/` (SDK/REST). Each page has a Markdown twin at `<url>.md`.

State of this machine **[run]** (`sbx daemon status`, `sbx ls`, `sbx diagnose`, `sbx secret ls`, `sbx skills ls`, `sbx template ls`, `sbx kit builder status`): daemon running and signed in; global network policy initialised as `balanced`; no sandboxes, secrets, skills, templates or MCP servers; kit builder sandbox not yet created; `~/.config/sbx/credentials.yaml` does not exist.

---

## 1. Kits

### Format

- The current format is **v3**. v1 and v2 (`spec.yaml` + `files/`) are deprecated as of 0.57.0. v3 needs sbx 0.45+. Built-in names (`claude`, …) are v3 workloads and accept only v3 mixins; versions cannot be mixed. **[doc]** https://docs.docker.com/sandboxes/kits/ , https://docs.docker.com/sandboxes-cli/release-notes/ (0.57.0 "Deprecations")
- A v3 kit is a directory holding a **YAML descriptor** and, optionally, a **Dockerfile**. Convention: `my-kit/my-kit.yaml` + `my-kit/my-kit.dockerfile` (same stem). The descriptor's first line is `# syntax=docker/sandbox-kit:3`. Alternatives: inline Dockerfile under `build: |`, an explicit `dockerfile:` path, or a descriptor embedded in a Dockerfile comment. **[doc]** https://docs.docker.com/sandboxes/kits/author/ ; **[spec]** `docs/spec/SPEC-v3.md` §3
- Three kinds: `workload` (base filesystem + launch command; one per sandbox), `mixin` (overlay added to a workload; many allowed), `set` (authoring-only bundle of published kits). **[doc]** https://docs.docker.com/sandboxes/kits/ ; **[spec]** §3.4, §4
- Top-level descriptor fields: `schemaVersion: "3"`, `kind`, `displayName`, `description`, `version`, `licenses`, `provides`, `requires`, `integrates`, `conflicts`, `capabilities`, `args`, and one of `build` / `dockerfile` / `kits`. Decoding is strict: unknown keys are errors. **[spec]** §1.2, §4
- A kit is built into an ordinary OCI image. A mixin contributes only the files its Dockerfile adds (use `FROM scratch` + `COPY`). The published descriptor is staged inside every sandbox at `/usr/share/sandbox/kit/<stem>/kit.yaml`. **[doc]** https://docs.docker.com/sandboxes/kits/author/tool-mixins/ ; **[spec]** §10
- A JSON Schema exists for editor validation: `https://raw.githubusercontent.com/docker/sandbox-kit-spec/main/schema/kit.schema.json`. **[spec]** `README.md`

### What a kit can add

| Need | Mechanism | Source |
|---|---|---|
| Files and binaries | Dockerfile `COPY` (image layers overlaid on the workload) | **[doc]** tool-mixins page |
| Generated files | `lifecycle@1` → `files[]` (`path`, `content`, `mode`, `overwrite`); written before the agent starts, owned by the agent; `${{ kit.args.X }}` and `${{ kit.env.X }}` expand, `$VAR` does not | **[spec]** `capabilities/com.docker.sandbox/lifecycle@1.md` |
| Install commands | `lifecycle@1` → `install[]`; run once at create, before the agent; default user root; see only env vars named in `env:` | **[spec]** lifecycle@1 |
| Startup commands | `lifecycle@1` → `startup[]`; run on every boot; default user `agent` (uid 1000). **In sbx they run alongside the agent, not before it**, so the agent may start first | **[doc]** https://docs.docker.com/sandboxes/kits/author/#choose-when-setup-runs |
| Environment variables | Dockerfile `ENV` in a mixin (merged additively into the composed image, `PATH` appended), or an arg with `env: NAME` (set at create via `--kit-arg`) | **[spec]** §10 (mixin image config), §6 (`args.*.env`) |
| Credentials | `credential@1`: names a service in the host secret store and the domains/headers the proxy injects it into | **[spec]** credential@1; **[doc]** https://docs.docker.com/sandboxes/kits/author/capabilities/ |
| Network allowances | `network-policy@1` (host lists per phase) or `network-policy@2` (adds HTTP method/path bounds). Allow lists union across kits; deny wins | **[spec]** network-policy@1/@2 |
| Claude Code skills | `agent-skill@1`: a directory in the kit image containing `SKILL.md`, exposed at `<skills dir>/<name>` (for the claude workload: `/home/agent/.claude/skills/<name>`). Local sandboxes only, sbx 0.48+. Still delivered when `--skills=off` | **[spec]** agent-skill@1; **[doc]** capabilities page |
| Agent instructions | `agent-context@1/@2`: text appended/indexed into the agent's `CLAUDE.md` (`/home/agent/.claude/CLAUDE.md` for claude) | **[doc]** https://docs.docker.com/sandboxes-cli/use-kits/#runtime-access-and-instructions ; **[run]** `sbx kit inspect docker.io/sbx/claude:latest` ("AI File") |
| Host service reachable inside | `host-port@1`: maps host `127.0.0.1:<host>` to sandbox `127.0.0.1:<container>`, bypassing network policy. Docker's support table says **"Not verified"** for sbx | **[spec]** host-port@1; **[doc]** capabilities page |
| Other | `port@1` (publish sandbox port), `volume@1`, `host-mount@1`, `ssh-agent@1`, `git-identity@1`, `long-running@1` (don't auto-stop), `resources@1` | **[doc]** capabilities page |

### How a kit is attached

- `sbx create AGENT|SANDBOX_KIT [PATH...] --kit REF` and the same on `sbx run`. `--kit` is repeatable and each must be a mixin. The first positional may itself be a workload kit reference instead of a built-in agent name. **[help]** `sbx create --help`, `sbx run --help`
- Arguments: `--kit-arg name=value` (all kits) or `--kit-arg <kit>.name=value` (one kit; the handle is the directory name for a local kit), and `--kit-args-file FILE`. Argument values are plain text and "can be recorded in shell history and sandbox state", so not for secrets. **[help]** `sbx create --help`; **[doc]** https://docs.docker.com/sandboxes-cli/use-kits/#pass-arguments-to-kits
- Declaratively: an `sbxenv.yaml` environment file lists `kits:` alongside `agent`, `workspace` (with `clone: true`), `env`, `secrets`, `bindings`, `ports`, and is applied with `sbx env create|run|exec|rm`. `sbx env` is itself experimental. **[help]** `sbx env --help`; **[doc]** https://docs.docker.com/sandboxes-cli/configuration/environment-files/
- The setting `kit.shortcuts.claude` makes the bare name `claude` resolve to a kit reference of your choosing (local sandboxes only). **[help]** `sbx create --help`; **[run]** `sbx settings ls --no-trunc`
- Kits are fixed at creation: "A sandbox keeps the kit configuration it was created with." To change kits, create a new sandbox. `sbx kit add` (add to an existing sandbox) is **deprecated** since 0.56.0. **[doc]** use-kits page; **[help]** `sbx kit add --help`

### Local directory vs registry

- **A local directory works with no registry.** `--kit ./my-mixin/` is in the help examples; the setting `kit.allowLocalKits` is `true` here. **[help]** `sbx create --help`; **[run]** `sbx settings ls`
- sbx builds a local (or git) source kit at sandbox creation and caches by source content + args. Unused build images are eligible for cleanup after seven days. Concurrent creates of the same source kit wait on one shared build. **[doc]** https://docs.docker.com/sandboxes-cli/use-kits/#choose-a-kit-source ; release notes 0.57.0
- Build backend: host Docker Buildx when Docker is available, otherwise a dedicated builder sandbox named `sbx-kit-builder` (created on first use; not yet created here). Declaration-only mixins (no Dockerfile) need neither. `SBX_KIT_BUILDER=host|sandbox` forces one. **[help]** `sbx kit builder --help`; **[run]** `sbx kit builder status`; **[spec]** `README.md` step 6
- ZIP: the help lists "directory, ZIP, git, or OCI" for `--kit`. But the docs say `sbx kit pack`, `push` and `pull` "are for v1 and v2 kits" and v3 kits are published with `docker buildx build -f my-kit.yaml … --push`. Whether a ZIP of a v3 directory is accepted is **[not found]**. **[help]** `sbx create --help`; **[doc]** https://docs.docker.com/sandboxes/kits/author/distribute/
- Remote sources are restricted by `kit.allowedSources`, which is `["docker.io/","dhi.io/"]` here. A git or ghcr.io source needs that setting widened. **[run]** `sbx settings ls`; **[doc]** use-kits "Restrict kit sources"
- An image present only in the host Docker image store cannot be used by reference; it must be pushed or consumed as a directory. **[doc]** distribute page
- Local-directory v3 kits cannot be signed; `kit.requireSignature` is `false` here. **[doc]** use-kits "Verify kit signatures"; **[run]** `sbx settings ls`
- Read-only checks available: `sbx kit validate REF [--offline]` and `sbx kit inspect REF [--resolved] [--offline]`. **[help]** `sbx kit validate --help`, `sbx kit inspect --help`. Note: `sbx kit inspect` on the published v3 claude kit printed args, image and entrypoint but **not** its capabilities; I had to read the registry annotation to see them. **[run]**

### Credential approval gotcha for custom kits

A kit not shipped with sbx that declares a `credential@1` needs a **binding** (your approval of which domains may receive the credential), stored in `~/.config/sbx/credentials.yaml`. Interactively sbx prompts. **Non-interactively (`--detach`, CI) the sandbox starts with the credential withheld and only a warning.** Pre-write the file or declare `bindings:` in `sbxenv.yaml`. **[doc]** https://docs.docker.com/sandboxes-cli/configuration/credentials/kit-approval/

### How stable is "experimental"

Evidence from the release notes (**[doc]** https://docs.docker.com/sandboxes-cli/release-notes/) and help:

- Every `sbx kit …`, `sbx skills …`, `sbx env …` help page opens with "EXPERIMENTAL: this command may change or be removed in future releases." **[help]**
- 0.57.0 (2026-12-16): kit formats v1 and v2 deprecated. Format v3 only became usable in 0.45.
- 0.56.0 (2026-12-09): `sbx kit add` deprecated.
- 0.55.0 (2026-11-30): eleven `DOCKER_SANDBOXES_*` environment variables (five of them kit settings) stopped being read; custom-secret header semantics changed and old secrets needed rebinding; fixed CVE-2026-136998 (a modified third-party kit could reuse an approved credential binding).
- 0.55.2: fixed "a daemon restart regression that could remove existing sandboxes".
- The spec itself is a milestone pre-release (`v3.0.0-m.13`), and Docker's own contrib kits carry the note "The format and runtime behavior may change before v3 is stable." **[spec]**; `docker/sbx-kits-contrib` `github-cli/README.md`
- Releases land roughly weekly.

**[inferred]** Treat the kit as a thin, regenerable artifact and pin the sbx version; expect to touch it on upgrades.

### Minimal example: binary + skill + env var + network allowance

Assembled from the official `review-skill`, `tool` and `claude-mixin` examples. **Not validated** (running `sbx kit validate` on a new directory risked creating the builder sandbox).

```text
worker-kit/
├── worker-kit.yaml
├── worker-kit.dockerfile
├── bin/worker                     # prebuilt static linux binary
└── skills/claim-task/SKILL.md
```

```dockerfile
# worker-kit/worker-kit.dockerfile
# syntax=docker/dockerfile:1
FROM scratch
COPY --chmod=0755 bin/worker /usr/local/bin/worker
# Keep skill sources outside ~/.claude/skills; the runtime assembles that directory.
COPY skills/claim-task /usr/share/worker-kit/skills/claim-task
ENV COORDINATOR_URL=http://host.docker.internal:7777
```

```yaml
# worker-kit/worker-kit.yaml
# syntax=docker/sandbox-kit:3
schemaVersion: "3"
kind: mixin
displayName: Orchestrator worker
version: "0.1.0"
provides: ["worker@0.1.0"]

capabilities:
  - type: com.docker.sandbox/agent-skill@1
    config:
      path: /usr/share/worker-kit/skills/claim-task   # must contain SKILL.md

  - type: com.docker.sandbox/network-policy@1
    config:
      runtime:
        allow:
          - localhost:7777        # host.docker.internal is translated to localhost; see section 4
```

```console
$ sbx create --name worker-1 --clone claude . --kit ./worker-kit
```

Unverified parts of this example: that a *kit-level* `localhost:PORT` allow behaves like `sbx policy allow network localhost:PORT` (the docs only show the latter), and that the port restriction holds (the spec says "Port suffixes are ignored for allow-list membership checks"; sbx local rules do honour ports).

---

## 2. `sbx skills`

- It manages one **host-wide shared skills store** (here `~/.local/state/sandboxes/sandboxes/agent-skills`, currently empty). By default every new sandbox for a supported agent gets the store linked read-only into the agent's skills directory (`/home/agent/.claude/skills` for Claude Code). **[help]** `sbx skills --help`; **[run]** `sbx skills ls`; **[doc]** https://docs.docker.com/sandboxes-cli/workflows/agent-skills/
- Subcommands: `add REPOSITORY [--skill NAME]` (from a **Git repository**: URL or GitHub `owner/repo`), `import` (copies from host agent directories, `~/.claude/skills` among them), `ls`, `rm`, `update`. There is no "add from a local directory" form. **[help]** `sbx skills add --help`, `sbx skills import --help`
- Per-sandbox mode at creation: `--skills off|readonly|readwrite`; default from setting `skills.defaultMode` (`readonly` here). Fixed for the sandbox's life. **[help]** `sbx create --help`; **[run]** `sbx settings ls`
- Timing: editing an existing skill is live; a newly added store entry reaches a running sandbox only on its next start; removal is immediate. **[help]** `sbx skills --help`
- A `readwrite` sandbox can modify skills every other sandbox loads. `sbx reset` clears the store. **[doc]** agent-skills page
- Relation to kits: the workload kit declares *where* skills go (`agent-skills@1`); a kit can *bundle* skills (`agent-skill@1`), and bundled skills are delivered even with `--skills=off`. A bundled skill whose name collides with a store entry makes the request unsatisfiable (no overwrite). **[spec]** agent-skill@1, agent-skills@1; **[doc]** capabilities page

**Verdict [inferred]:** `sbx skills` is the wrong route for Worker skills. It is global to every sandbox on the machine, sourced only from git repos or the user's own agent directories, and not versioned with the Worker binary. Bundle Worker skills in the kit with `agent-skill@1`, and create Workers with `--skills=off` so the user's personal store neither leaks in nor collides.

---

## 3. Workspace modes and getting commits out

### Flags

| Mode | How | Source |
|---|---|---|
| Direct mount (default) | `sbx create claude PATH` / `sbx run claude [PATH]`; read-write bind of the host directory at the same absolute path | **[help]** `sbx create --help`; **[doc]** https://docs.docker.com/sandboxes-cli/usage/#git-workspace-modes |
| Clone mode | `sbx create --clone claude PATH` (create-time only; cannot be changed later). In `sbxenv.yaml`: `workspace: {path: ., clone: true}` | **[help]** `sbx create --help`; **[doc]** usage "Clone mode", environment-files "workspace" |
| Mountless | `sbx create claude` with no path; agent works in `/home/agent/workspace` inside the VM | **[doc]** https://docs.docker.com/sandboxes/security/isolation/#mountless |
| Extra mounts | additional `PATH[:TARGET][:ro]` arguments; always direct mounts, even in clone mode | **[help]** `sbx run --help`; **[doc]** usage "Multiple workspaces" |

There is no "copy" mode distinct from clone.

### Git state inside a clone-mode sandbox

All **[doc]** https://docs.docker.com/sandboxes-cli/workflows/git/#clone-mode , https://docs.docker.com/sandboxes-cli/usage/#clone-mode , https://docs.docker.com/sandboxes/security/isolation/#clone-mode :

- The host repo's Git root is bind-mounted **read-only at `/run/sandbox/source`**. That includes untracked and git-ignored files (`.env`) and `.git/config`. "Clone mode protects your host repository from modification, not from inspection."
- The agent works in a **private clone on a separate volume**, with its own index, refs and config. It is "not a Git worktree linked to your host checkout".
- Branch: "The clone follows whichever ref your host repository has checked out at create time. No branch is created automatically." The agent (or we) must create the task branch.
- Remotes: the clone **inherits the host repo's remotes** (`origin`, `upstream`, …) with their URLs, except local-path remotes. With setting `clone.originFromSource=true`, `origin` instead points at `/run/sandbox/source` (fetch-only), which lets the sandbox `git fetch origin` to pick up new host commits.
- Requirements: the primary workspace must be a Git repo; clone mode is refused from a secondary worktree (must run from the main checkout).
- Volume size is set with env var `DOCKER_SANDBOXES_CLONED_WORKSPACE_SIZE` at creation. **[doc]** https://docs.docker.com/sandboxes-cli/troubleshooting/
- The clone's path inside the sandbox is **[not found]** (docs say only "the clone directory"; `WORKSPACE_DIR` names it at runtime).

### How changes come back

sbx does **not** sync anything. Three routes:

1. **Host fetches from the sandbox.** Creating a clone-mode sandbox adds a git remote **`sandbox-<name>`** to the *host* repository. `git fetch sandbox-<name>` pulls the sandbox's commits through the daemon socket (restricted to the host user). **[help]** `sbx create --help` (`--clone` flag text); **[doc]** git workflow "Sandbox remote behavior"
   - The sandbox must be **running**: "`sbx stop` makes the remote unavailable… fetching doesn't start it automatically."
   - `sbx rm` removes the remote and **drops the clone**; fetch first.
   - A legacy mode (`clone.legacyTcpRemote`) exposes an unauthenticated localhost git port; leave it off.
   - Documented CI pattern: `sbx create --name ci-task --clone claude .` → `sbx exec ci-task -- claude --dangerously-skip-permissions -p "…"` → `git fetch sandbox-ci-task` → `sbx rm --force ci-task`. **[doc]** https://docs.docker.com/sandboxes-cli/workflows/automation/
2. **The agent pushes to a real remote** (`origin` is inherited), using whatever GitHub credential or SSH agent the sandbox has. See section 5.
3. **`sbx cp SANDBOX:/abs/path ./`** for arbitrary files (absolute sandbox paths only; no sandbox-to-sandbox copy). **[help]** `sbx cp --help`

Side effect to note: route 1 writes a remote entry into the user's host `.git/config` per sandbox. **[doc]**

---

## 4. Reaching the host from inside a sandbox

- **Hostname: `host.docker.internal`.** "Use this instead of `127.0.0.1` or your machine's local network IP address, which are not reachable from inside the sandbox." **[doc]** https://docs.docker.com/sandboxes-cli/workflows/development/#accessing-host-services-from-a-sandbox
- **Blocked by default.** The proxy translates `host.docker.internal` to `localhost` before forwarding, and the policy is evaluated on `localhost:<port>`. On this machine, with the `balanced` preset:
  `sbx policy check network -v host.docker.internal:8080` → `Denied: localhost:8080 … no matching allow rule (default deny)`. **[run]**
- **Allow one host port:** `sbx policy allow network localhost:7777` (global), or per sandbox `sbx policy allow network --sandbox worker-1 localhost:7777`. Rules take effect immediately; sandbox-scoped rules are removed with the sandbox. **[doc]** same page; **[help]** `sbx policy allow network --help`; **[doc]** https://docs.docker.com/ai-governance/local/network-rules/
- HTTP rules can narrow further: `--method GET,POST --path '/v1/**'` on an allow or deny. HTTP rules need a hostname, not an IP. **[help]** `sbx policy allow network --help`
- All outbound TCP goes through a host-side proxy (forward proxy for HTTP/HTTPS, transparent for other TCP). UDP is off by default; ICMP is blocked; DNS goes through an internal policy-enforcing resolver. **[doc]** https://docs.docker.com/sandboxes/architecture/#networking , https://docs.docker.com/sandboxes/security/defaults/
- Under `balanced`, a request no rule matches is **blocked and recorded as a pending approval** (`sbx policy approval ls|respond`); the triggering request still fails. **[doc]** https://docs.docker.com/ai-governance/local/approvals/
- **`sbx port` works the other way only:** it publishes a *sandbox* port to the *host* (`[[HOST_IP:]HOST_PORT:]SANDBOX_PORT[/PROTOCOL]`, bound on host loopback by default). Also `-p/--publish` at create. The service inside must listen on `0.0.0.0`. **[help]** `sbx port publish --help`; **[doc]** development page
- The reverse mapping as a kit capability, `host-port@1` (host loopback service appears at sandbox `127.0.0.1:<port>`, no network-policy rule needed), exists in the spec. Docker's support table lists it as "Not verified"; the type string is present in the 0.57.0 binary. Support is therefore **unconfirmed**. **[spec]** host-port@1; **[doc]** capabilities page; **[run]** `strings sbx | grep host-port@1`
- Sandboxes cannot talk to each other directly, and cannot reach the host Docker daemon. **[doc]** security defaults page
- Whether the Coordinator must bind `127.0.0.1` specifically: **[inferred]** yes, since the proxy forwards to `localhost`; binding loopback also keeps it off the LAN.

---

## 5. Credentials (GitHub and Anthropic)

### Mechanism

- Secrets live on the host: OS keychain, with a file-store fallback on Linux sessions without keychain access. **[doc]** https://docs.docker.com/sandboxes/credentials/storage/
- **Proxy injection, not env vars or files.** The agent sees a placeholder (for example `proxy-managed`); the host-side proxy checks the destination against policy, then swaps the placeholder for the real credential in the outgoing header. "The secret is never exposed directly." Only the HTTP/HTTPS forward proxy injects; injection is HTTPS-only by default. **[help]** `sbx secret --help`; **[doc]** https://docs.docker.com/sandboxes/credentials/injection/ , https://docs.docker.com/sandboxes/architecture/#follow-an-authenticated-request
- Set with `sbx secret set SERVICE` (prompt, stdin, `-t`), or a dynamic source: `--command 'gh auth token'`, `--ref op://…`, AWS ARN (resolved on the host, cached 55 minutes by default). Scope is **global by default, or one sandbox with `--sandbox NAME`**; the sandbox-scoped value wins, and local changes apply to running sandboxes. **[help]** `sbx secret set --help`; **[doc]** https://docs.docker.com/sandboxes-cli/configuration/credentials/
- `sbx secret import` picks up host env vars such as `ANTHROPIC_API_KEY`, `GH_TOKEN`, `GITHUB_TOKEN`. **[help]** `sbx secret import --help`; **[doc]** secret-sources page
- **Can the agent read the raw secret?** Proxy-managed API keys: no. Exceptions the docs call out: anything you put in an env var or file is readable; a kit can request OAuth `passthrough` (real token returned to the sandbox); and if the user runs an interactive login *inside* the sandbox, the client may save credential files there. **[doc]** https://docs.docker.com/sandboxes/security/isolation/#credential-isolation , credentials storage page

### Anthropic

- API key: `sbx secret set anthropic`; injected as `x-api-key` on `api.anthropic.com` and `mcp-proxy.anthropic.com`. **[reg]** `docker.io/sbx/claude:latest` descriptor (version 2.1.358)
- Subscription: if no key is set, `/login` inside Claude Code does OAuth. With managed OAuth "the local proxy keeps the tokens on the host by default. The agent receives placeholders" (the descriptor uses sentinels `sk-ant-oat01-proxy-managed` / `sk-ant-ort01-proxy-managed` in `~/.claude/.credentials.json`). **[doc]** https://docs.docker.com/sandboxes-cli/agents/claude-code/#authentication , injection page; **[reg]**
- Host `~/.claude` (settings, hooks) is **not** imported into sandboxes; only project-level config in the workspace and the shared skills store. **[doc]** https://docs.docker.com/sandboxes-cli/faq/
- The claude workload launches `claude --dangerously-skip-permissions` by default. **[run]** `sbx kit inspect docker.io/sbx/claude:latest`; **[doc]** claude-code page

### GitHub

- `sbx secret set github` (commonly `--command 'gh auth token'`). The `github` service's local domains are `api.github.com`, `github.com`, `raw.githubusercontent.com`, `gist.github.com`, `copilot.github.com`, `api.githubcopilot.com`. The docs say `gh` then "works inside the sandbox without any additional configuration" and the agent can `gh pr create`. **[doc]** https://docs.docker.com/sandboxes-cli/workflows/authentication/#github-cli , credentials page "Built-in services"
- **Conflict I could not resolve:** the published v3 `docker.io/sbx/claude` descriptor declares a credential for `anthropic` only, no `github` credential, though the image ships `gh` 2.108.0. The separately published mixin `docker.io/sbx/github-cli` is what declares the `github` credential (injected as `Authorization: Bearer` on `api.github.com`, `uploads.github.com`, `github.com`, env `GH_TOKEN` = sentinel). Whether a stored `github` secret is injected into a plain `sbx create claude` sandbox without that mixin is **unverified**. **[reg]** both descriptors
- **Scopes:** sbx does not mint or scope tokens. The credential has exactly the scopes of the token you store. With `gh auth token` that is the user's own `gh` login token. **[doc]** authentication page; **[inferred]** on breadth
- **Limiting it:**
  - *Per sandbox:* `sbx secret set github --sandbox NAME` gives one sandbox its own (narrower) token. **[help]** `sbx secret set --help`
  - *Per repo / push-but-not-PR, at the token:* a GitHub fine-grained PAT is per-repository, and "Pull requests" is a separate repository permission from "Contents"; `POST /repos/{owner}/{repo}/pulls` is listed only under "Pull requests: write". A token with Contents: write and no Pull requests permission can push but not open PRs. **[doc]** https://docs.github.com/en/rest/authentication/permissions-required-for-fine-grained-personal-access-tokens
  - *At the network boundary:* local policy supports HTTP rules, and deny wins: `sbx policy deny network [--sandbox NAME] api.github.com --method POST --path '/repos/*/*/pulls'`. The proxy terminates TLS for such hosts and answers 403; connections it cannot inspect are blocked rather than waved through. Git-over-HTTPS is path-distinguishable too (`*/git-upload-pack` vs `*/git-receive-pack`). **[help]** `sbx policy deny network --help`; **[doc]** https://docs.docker.com/ai-governance/reference/network-rules/ ; **[spec]** `examples/gh/gh.yaml` comments, network-policy@2
  - Caveat **[inferred, not checked against a primary source]:** `gh pr create` talks to GitHub's GraphQL endpoint (`POST /graphql`), which a path rule cannot tell apart from other GraphQL calls. A path deny on the REST route alone is probably not sufficient; the token permission is the dependable control.
  - *No credential at all:* give the sandbox no GitHub secret and have the host `git fetch sandbox-<name>` (section 3).

### SSH agent: a second, quieter credential path

- `ssh.agentForwardingEnabled` is **`true` by default** (and here). When the creating client has `SSH_AUTH_SOCK`, the host agent is forwarded; sandbox processes can list keys and request signatures (not extract keys). **[run]** `sbx settings ls`; **[doc]** https://docs.docker.com/sandboxes-cli/workflows/git/#configure-ssh-agent-forwarding
- A v3 kit must request `ssh-agent@1` to receive it. The published `docker.io/sbx/claude` kit **does** request it: `optional: true`, `phase: runtime`, `unrestricted: true`. **[reg]**
- Network: `github.com:22` is denied under `balanced`, but **`ssh.github.com:443` is allowed** (it matches the preset's `**.github.com:443`). **[run]** `sbx policy check network github.com:22` → Denied; `sbx policy check network ssh.github.com:443` → Allowed
- **[inferred]** So a default claude sandbox, created from a shell with keys loaded in an SSH agent, can very likely `git push` as the user over SSH-on-443 with no GitHub token stored anywhere. An SSH key cannot open a PR (that is an API call), but it can push to every repo the key can. To close it: `sbx settings set ssh.agentForwardingEnabled false` + `sbx daemon restart`, or run the Coordinator (the creating client) without `SSH_AUTH_SOCK`, or deny `ssh.github.com`.

---

## 6. Delivering a per-sandbox secret (a Worker token)

| Option | How | Agent can read it? | Notes | Source |
|---|---|---|---|---|
| Env at creation | `sbx create -e WORKER_TOKEN=… ` or `--env-file FILE`; bare `-e KEY` copies from the caller's environment (keeps the value out of argv) | Yes | Stored with the sandbox; applies to all sessions. `SANDBOX_NAME`/`SANDBOX_ID`/`WORKSPACE_DIR`/`IS_SANDBOX` cannot be overridden this way | **[help]** `sbx create --help`; **[doc]** usage "Set environment variables" |
| Env per command | `sbx exec -e WORKER_TOKEN=… NAME cmd` / `--env-file` | Yes (that process tree) | Not persisted | **[help]** `sbx exec --help` |
| File after creation | `sbx cp ./token NAME:/home/agent/.worker/token` (absolute path; uid/gid/mode preserved from Linux host) or `sbx exec NAME bash -c '…'` | Yes | `/etc/sandbox-persistent.sh` is the documented place to persist exports for later sessions | **[help]** `sbx cp --help`; **[doc]** usage page |
| Custom secret, proxy-injected | `printf %s "$TOKEN" \| sbx secret set-custom --sandbox NAME --host <host> --env WORKER_TOKEN --header Authorization --value-stdin` | **No**: env var holds a placeholder; proxy substitutes the real value in the bound header on requests to the host | Experimental. Value ≥ 8 chars. For plain HTTP to the host you must also `sbx settings set secret.allowPlaintextHTTP localhost` (covers `http://localhost` and `http://host.docker.internal`, not loopback IPs). Whether it can be set before the sandbox exists is untested (`sbx secret set --sandbox` for a missing name is accepted with a warning per the 0.56.0 notes) | **[help]** `sbx secret set-custom --help`; **[doc]** https://docs.docker.com/sandboxes-cli/configuration/credentials/custom-secrets/ , settings `secret.allowPlaintextHTTP` |
| Kit-declared service secret | kit declares `credential@1` with `service: orchestrator-worker`; host runs `sbx secret set orchestrator-worker --sandbox NAME` | No (if `proxyManaged`) | Needs a binding approval; withheld silently-with-warning in non-interactive runs unless pre-approved | **[doc]** kit-approval page, credentials page "Services declared by kits" |
| `sbxenv.yaml` `secrets:` | per-environment, stored at sandbox scope at creation; `value`, `ref` or `command` | No (proxy) | Only for service names; `sbx env` is experimental | **[doc]** environment-files "secrets" |
| Kit arg | `--kit-arg token=…` | Yes | **Do not use**: "can be recorded in shell history and sandbox state" | **[doc]** use-kits |
| Kit file | baked into the kit image | Yes | Same for every sandbox; not per-sandbox | **[inferred]** |

Two no-secret alternatives worth knowing:

- **Per-sandbox port as identity [inferred from verified parts]:** allow rules can be scoped to one sandbox and one port (`sbx policy allow network --sandbox worker-1 localhost:7001`). The Coordinator could listen on one loopback port per Worker; sbx's policy then guarantees which sandbox is on which port. Other local host processes can still connect, so this identifies the sandbox, it does not authenticate against the host.
- **MCP gateway identity headers:** `sbx mcp add NAME --url http://127.0.0.1:PORT/mcp --sandbox-identity-headers` makes each sandbox's host-side MCP gateway send `X-SBX-Sandbox-ID` and `X-SBX-Sandbox-Name`. This only applies if the Coordinator is exposed to Workers as an MCP server; Docker says to "treat these headers as request metadata and configure server authentication separately". **[help]** `sbx mcp add --help`; **[doc]** https://docs.docker.com/sandboxes-cli/mcp-gateway/#send-sandbox-identity-headers

---

## 7. Sandbox identity

- **Name:** `--name` at creation; default `<agent>-<workdir>`; 2–63 chars of letters, digits, hyphens, periods; `default` is reserved. Names match case-insensitively for volume reuse. **[help]** `sbx create --help`; **[doc]** use-kits
- **From the host:** `sbx ls` (name, agent, status, ports, workspace; `-q` names only; `--json`), where the JSON has an `id` field (the sandbox ID) and `effective_working_dir`. `sbx inspect NAME [--json]` shows agent, kits, state, auth mode, workspace and mounts, network policy, secrets, ports, sessions. `sbx run -d` prints the sandbox ID. **[help]** `sbx ls --help`, `sbx inspect --help`, `sbx run --help`; **[doc]** mcp-gateway page (`id` field), release notes 0.57.0
- **From inside:** env vars `SANDBOX_NAME`, `SANDBOX_ID`, `WORKSPACE_DIR`, `IS_SANDBOX=1`, set by the runtime and not overridable by kits or `--env` (since 0.56.0). `SBX_AGENT` holds the agent name. The ID is stable across restarts, new after delete-and-recreate under the same name, and opaque. **[doc]** https://docs.docker.com/sandboxes-cli/faq/#how-can-i-identify-a-local-sandbox-from-its-shell , release notes 0.56.0, kits author page; **[spec]** sbx@1 "Workspace and sandbox environment"
- Caveat: these are launch inputs. "A process can still change its own environment." They tell an honest Worker who it is; they prove nothing to the Coordinator. **[spec]** sbx@1
- Older sandboxes used `SANDBOX_VM_ID`. Hostname inside the sandbox: **[not found]**.

---

## 8. Driving a sandbox from the host

- **`sbx exec [flags] SANDBOX COMMAND [ARG…]`**: runs a command; **starts a stopped sandbox first**; flags `-e/--env`, `--env-file`, `-i`, `-t`, `-u/--user` (e.g. `-u root`), `-w/--workdir`, `--no-progress`. Exit status is the command's; 125 if sbx could not run it (e.g. no such sandbox); 127 for a missing executable. Foreground only, no detach. Starts in the primary workspace by default. A command passed directly does not start a shell, so wrap in `bash -c` if it needs `/etc/sandbox-persistent.sh` exports. **[help]** `sbx exec --help`; **[doc]** usage "Run commands inside a sandbox", automation page
- **Lifetime:** a local sandbox "stops automatically shortly after its last session disconnects". Keep it up with `sbx run -d` (detached; permanent for that sandbox) or a kit declaring `long-running@1`. **[doc]** usage "Create without attaching"; kits author page
- **Running the agent headlessly:** `sbx exec NAME -- claude --dangerously-skip-permissions -p "…"` (documented CI pattern), or `sbx run --name NAME claude -- "prompt"` for an attached session. The kit capability `agent-sessions@1` is "declaration only": sbx does not execute it. **[doc]** automation page, claude-code page, capabilities page
- **`sbx cp SRC DST`**: either side is `SANDBOX:/absolute/path`; directories copy as a unit; no sandbox-to-sandbox; symlinks escaping mounted workspaces are refused. **[help]** `sbx cp --help`
- **Templates:** `sbx template save SANDBOX TAG [--output file.tar]` snapshots a sandbox's container filesystem into the local image store; reuse with `sbx run --pull never -t TAG AGENT [WORKSPACE]`; `sbx template load FILE` imports. A template carries **image content only**; the kit still supplies credentials, network rules and hooks. Mounts and `/var/lib/docker` are not captured; any secrets written inside are. **[help]** `sbx template --help`, `sbx template save --help`; **[doc]** usage "Saving a sandbox as a template"
- **Scripting conventions:** `--format json|yaml` / `--json` on list/inspect commands; results on stdout, progress and warnings on stderr; `--no-input` (global) makes prompts fail instead of blocking; confirmations cannot be piped, use `--force`; `sbx rm` refuses a running sandbox without `--force`. **[doc]** automation page; **[help]** `sbx --help`
- **SDK / REST API:** Go and TypeScript SDKs and a REST API exist for the local daemon, but local use requires enabling the experimental `feature.runtime-backend`, which switches *every* new local sandbox to an experimental runtime ("An `sbx` update can make those sandboxes stop working"). Not a v1 foundation. **[doc]** https://docs.docker.com/sandboxes-api/connect/
- **Resources:** `--cpus` (default all host CPUs) and `-m/--memory` (default 50% of host memory, 512 MiB–32 GiB) per sandbox. Each sandbox has its own VM, Docker daemon and image cache. **[help]** `sbx create --help`; **[doc]** architecture page

---

## 9. Isolation model

Each local sandbox is a **microVM with its own Linux kernel** (KVM on this host), not a container sharing the host kernel. Inside, the agent is a non-root user with `sudo`, a private Docker Engine, and full control of the VM filesystem; the hypervisor is the boundary, not in-VM privilege. **By default it can reach:** the workspace you mount (read-write) or, in clone mode, the host repo read-only plus its private clone; the shared skills store (read-only); outbound TCP to destinations an allow rule matches (under `balanced`: AI provider APIs, package registries, GitHub/GitLab/Bitbucket, container registries, broad cloud wildcards such as `**.amazonaws.com` and `**.googleapis.com`), always via a host proxy that also injects credentials; a forwarded SSH agent when present; and MCP servers registered on the host gateway. **It cannot reach:** the rest of the host filesystem, host processes, the host Docker daemon, other sandboxes, host `localhost` services (until an allow rule for `localhost:<port>` exists), ICMP, UDP (unless the experimental feature and rules are enabled), or any raw proxy-managed secret. Not changeable by policy: host filesystem outside mounts, host Docker daemon, sandbox-to-sandbox traffic, ICMP. **[doc]** https://docs.docker.com/sandboxes/security/isolation/ , https://docs.docker.com/sandboxes/security/defaults/ , https://docs.docker.com/sandboxes/architecture/ ; **[run]** `sbx policy ls --wide`, `sbx diagnose`

---

## Implications for the design

1. **Ship the Worker CLI and skills as one local-directory v3 mixin.** `sbx create --name <worker> --clone claude <repo> --kit <path>/worker-kit --skills=off`. Binary via Dockerfile `COPY` from `scratch`; skills via `agent-skill@1`; Coordinator URL via `ENV`; no registry needed. Keep the kit declaration-light: if it declares no `credential@1`, there is no approval prompt to trip over in unattended creation.
2. **Have a fallback that does not depend on kits.** Everything a kit does for us can be done imperatively after `sbx create`: `sbx cp` the binary and skill directories in, `sbx policy allow network --sandbox …`, `sbx exec` for setup. Kits are the churniest surface in sbx; the fallback uses only stable commands.
3. **Host reachability is one rule.** Workers call `http://host.docker.internal:<port>`; the Coordinator adds `sbx policy allow network --sandbox <worker> localhost:<port>` at provisioning (scoped per sandbox, removed automatically with it). The Coordinator should bind loopback. It is reachable by any allowed sandbox and any local process, so it must authenticate callers.
4. **Token delivery: start with `-e` at creation (bare `-e WORKER_TOKEN` from the Coordinator's environment), accept that the Worker can read it.** The Worker is the principal the token represents, so readability is inherent to a bearer token it must present. The proxy-injected custom secret (`sbx secret set-custom --sandbox`) is the upgrade if we want the token unexfiltratable, at the cost of an experimental command and a global setting change. Per-sandbox allow-rule ports can bind identity to the sandbox without any secret.
5. **Never trust `SANDBOX_NAME`/`SANDBOX_ID` as sent by a Worker.** They are convenient self-knowledge, not proof.
6. **Commits can leave without any GitHub credential in the sandbox:** clone mode + the Coordinator running `git fetch sandbox-<name>` in the host repo while the sandbox is running. That makes the trusted side the only one that touches `origin`. The fetch must happen before `sbx stop`/`sbx rm`. This is the cleanest fit for an untrusted Worker.
7. **If Workers push and open PRs themselves** (the user's stated preference, for PR-description context), the control over *what* they can do is the token, not sbx: a fine-grained PAT scoped to the one repo, stored per sandbox with `sbx secret set github --sandbox`. "Push but no PR" is expressible there (Contents: write, no Pull requests). Network HTTP rules are a second layer, not the primary one.
8. **Decide the SSH-agent question explicitly.** By default a claude sandbox may get the user's forwarded SSH agent, unrestricted, with `ssh.github.com:443` reachable. If Workers are untrusted, start the Coordinator without `SSH_AUTH_SOCK` or disable forwarding.
9. **Clone mode leaks the working directory read-only**, including `.env`, `.git/config` and `.scratch/`. Keep secrets out of the repo directory.
10. **Tighten the preset for Workers.** `balanced` allows broad cloud wildcards. Per-sandbox `--deny-network` at creation, or a `deny-all` preset plus kit allow rules, narrows exfiltration paths. Unmatched requests under `balanced` create pending approvals the Coordinator could surface (`sbx policy approval ls --json`).
11. **Lifecycle:** sandboxes auto-stop after the last session; use `sbx exec` (auto-starts) per task or `sbx run -d` to keep one up. `sbx exec` is foreground, so the Coordinator owns a process per running agent.
12. **Drive via the CLI with `--json`/`--no-input`, not the SDK.** The local API requires an experimental runtime switch.

## Open questions research could not settle

**Update 2026-12-27:** these were tested hands-on; the results are in [the sbx trial](../issues/15-sbx-trial.md). In short: 1 yes, no mixin needed; 2 yes and the port is enforced; 3 no; 4 no; 5 yes, via the builder Sandbox, 34 s; 6 and 7 work; 8 `localhost` only; 9 no, but they are in sbx's state files; 10 GraphQL; 11 about 30 s, and a running `exec` keeps it up; 12 the Sandbox name.

Each needs a short hands-on test with a throwaway sandbox:

1. Does a stored `github` secret get injected into a plain `sbx create claude` sandbox, given the published claude kit declares no `github` credential? Or is the `sbx/github-cli` mixin required?
2. Does a kit-level `network-policy@1` entry `localhost:<port>` open `host.docker.internal:<port>`, and is the port restriction enforced for kit rules?
3. Is `host-port@1` honoured by 0.57.0 (Docker's table says "Not verified")?
4. Does `--kit` accept a ZIP of a v3 kit directory, or only v1/v2 ZIPs?
5. Does the example kit above validate and build (`sbx kit validate ./worker-kit --offline`), and which build backend is used on this host (host Buildx vs the `sbx-kit-builder` sandbox)? How long does the first build take?
6. Inside a clone-mode sandbox: the clone's path, the checked-out ref (detached or branch), the exact remote list, and whether `git fetch sandbox-<name>` works from a non-interactive service process and exposes all branches.
7. Does SSH to `ssh.github.com:443` actually pass the transparent proxy with the forwarded agent (the policy check says allowed; the end-to-end push is untested)?
8. For a custom secret aimed at the host service: must `--host` be `localhost` or `host.docker.internal`, and does injection work over plain HTTP once `secret.allowPlaintextHTTP=localhost`?
9. Are `-e` values visible in `sbx inspect --json` output (relevant to who on the host can read Worker tokens)?
10. Does `gh pr create` use `POST /graphql` (so that a REST-path deny does not stop it)? Check against the `gh` source or a policy log.
11. How long is "shortly after" for auto-stop, and does an in-flight `sbx exec` count as a session that keeps the sandbox (and its `sandbox-<name>` remote) alive?
12. The hostname inside a sandbox (not documented).
