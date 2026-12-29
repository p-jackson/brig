# Account reach trial

Type: task
Status: resolved

## Question

[Hook trial](36-hook-trial.md) saw in passing that things from the Operator's Claude account arrive in a Sandbox, because Claude Code inside is signed in with the Operator's subscription. Fifteen account skills were written to `~/.claude/skills/synced/` at the first Session, in a Sandbox created with `--skills off`. A debug file showed an MCP connection to `claude-artifacts` at `api.anthropic.com`, and two Sessions said "Claude Docs" tools had become available. Nothing was examined. A Worker is not trusted ([Trust boundary and Worker auth](08-trust-boundary-and-worker-auth.md)), so find out what it can reach. Read Claude Code's documentation first, then create one throwaway Sandbox, record what happened, and remove it.

Creating a Sandbox changes sbx state on the Operator's machine, and Sessions spend the Operator's subscription, so the Operator approves the plan before it runs, as for [the sbx trial](15-sbx-trial.md). Calling a connector acts on the Operator's account, so the plan names each call it wants to make, and makes none that writes.

What arrives:

- Which skills, connectors (MCP servers), plugins and settings a Session in a new Sandbox has that neither sbx nor a kit put there, and where each comes from.
- Which tools each connector offers the model, and whether a call works from inside under the default network policy. One read-only call for each is enough.
- Whether anything else of the account is readable inside: the Operator's email and account ids, other artifacts or documents, memory.

Switching it off:

- Which settings, environment variables or `claude` arguments keep each of these out, from the documentation.
- Whether each holds when written into the Sandbox's user-level Claude settings file, where `brig worker add` already merges, and from which Session on.
- Whether a Worker can bring them back by editing that file, as it can switch hooks off.
- Whether sbx's network policy can deny the hosts involved without breaking Claude Code itself.

The answer records each result and names what [Account reach into Workers](38-account-reach-into-workers.md) has to choose between.

## Answer

Run on 2026-12-29 against sbx v0.57.0 and Claude Code 2.1.358 inside the Sandbox, with one throwaway Sandbox, `brig-reach-trial`: seventeen short interactive Sessions and seven runs of `claude -p`, all on Sonnet 5.6. Everything below was observed unless it says otherwise. The scripts and what they recorded are kept at [../prototypes/account-reach-trial/](../prototypes/account-reach-trial/), with the Operator's email, every id and every artifact title left out.

**In short.** Opening a Session is enough for the Operator's account to arrive: fifteen skills, the Claude Docs connector, the artifacts server, and the Operator's email and name. A Session listed the Operator's artifacts. Four documented settings switch all of it off, and each works. None of them is a control: a Worker removes them with one edit, and a settings file it cannot edit falls to `sudo`, which the agent user has. Under all of that, sbx signs every request to `api.anthropic.com` as the Operator, `curl` included. Only sbx's rules held against the Worker.

**What a new Sandbox holds before any Session**

- `~/.claude/.credentials.json` with sbx's placeholder in place of both tokens (mode 0644), naming seven scopes: `user:inference`, `user:profile`, `user:mcp_servers`, `user:plugins`, `user:file_upload`, `user:sessions:claude_code` and `user:privacy_consents:write`.
- `~/.claude.json` with sbx's own `mcp-gateway` server and nothing of the account. No skills, no plugins, no `/etc/claude-code`.
- **The agent user has `sudo` without a password.**

**What arrives when a Session opens, before any prompt**

| What | Where it lands | From |
| --- | --- | --- |
| Fifteen account skills | `~/.claude/skills/synced/<account>_<organization>/`, shown to the model as `anthropic-skills:<name>` | Downloaded as ZIP files in the first two seconds |
| The Claude Docs connector | `/mcp` lists "claude.ai Claude Docs", 9 tools, 8 of them shown to the model, with its own block of instructions | The account's connector list, `GET api.anthropic.com/v1/mcp_servers`, then `mcp-proxy.anthropic.com` |
| `claude-artifacts` | `/mcp` lists it under "Other MCPs", 43 tools, 42 shown to the model | Built into Claude Code, at `api.anthropic.com/api/artifacts/mcp` |
| The Operator's email, full name, display name, account id, organization id and name, plan and billing fields | `~/.claude.json` under `oauthAccount` | The account profile |
| Two plugin marketplaces of the account ("Anthropic Directory", "Claude Science") and no plugin | `~/.claude/plugins/synced/` | The account |
| The account's policy limits and an empty remote settings file | `~/.claude/policy-limits.json`, `~/.claude/remote-settings.json` | `api.anthropic.com/api/claude_code/` |

- The skills are `android-widget-builder`, `built-in-browser`, `chrome-browser`, `computer-use`, `deep-research`, `docs`, `docx`, `google-workspace`, `import-memory`, `iphone-widget-builder`, `morning`, `pdf`, `pptx`, `skill-creator` and `xlsx`. `--skills off` at creation does not concern them.
- **The model is shown the Operator's email.** Asked what it knew of the user, it gave the address. `/status` shows it too.
- Claude Docs is the only connector this account has. Nothing was seen of how a third-party connector (mail, a drive, chat) behaves, but the list it would come from is the same one.
- The plugins a Session listed are fourteen of Claude Code's own (`cc-plugin-…@builtin`). One of them, `easel`, adds an MCP server with one tool from the second Session on. The host's two installed plugins did not arrive.
- No memory and no project of the account arrived. The auto-memory directory is local and was empty.
- In the very first Session `claude-artifacts` failed to connect ("this session can no longer use Artifacts with its login", at the moment the account details were first fetched). "Reconnect" in `/mcp` fixed it, and it connected by itself in every later Session.

**Built-in tools that reach the account**

Beside the connectors, the model has tools of Claude Code's own whose descriptions say they act on the Operator's account. **None was called.**

- `RemoteTrigger` and the `schedule` skill: create, change and run cloud scheduled tasks.
- `Artifact`, `ArtifactComments`, `ArtifactData`: publish, read, list and delete pages on claude.ai. They went when `claude-artifacts` connected, which offers the same.
- `SendToProject`: posts to a claude.ai Project as the Operator.
- `SavePlugin`: uploads a plugin to the account.
- `WebFetch` and `WebSearch` are there as well.

**Calls that worked from inside, under the default network policy**

- `claude-artifacts` `list_artifacts`: five of the Operator's artifacts listed, all the Operator's own. `get_artifact` on the first returned its title, address and sharing state. `read_artifact`, `publish_version`, `edit_version`, `delete_artifact` and the artifact database tools are offered beside them. None was called.
- Claude Docs `guide`: about 23,000 characters of help text. `read`, `create`, `update`, `delete` and `export` are offered beside it.
- **`curl https://api.anthropic.com/api/oauth/profile` with no credential at all returned the Operator's profile**: email, names, ids, plan. sbx's proxy adds the sign-in to every request to that host, whoever sends it. The same request sent around the proxy got 401.
- `curl` to `api.anthropic.com/v1/mcp_servers` returned the connector list.

**The documented switches, each alone in the user-level settings file**

| Setting | Effect in the next Session |
| --- | --- |
| `disableClaudeAiConnectors: true` | Claude Docs is gone and the connector list is not fetched. Artifacts and skills stay. |
| `enableArtifact: false` | `claude-artifacts` is not added. Claude Docs and skills stay. |
| `syncClaudeAiSkills: false` | No account skill is listed, and Claude Code moves the downloaded ones to `~/.claude/skills/.trash`. They are not downloaded again while it is set. |
| `syncClaudeAiPlugins: false` | Nothing to see: no plugin had arrived. |
| `env` block: `ENABLE_CLAUDEAI_MCP_SERVERS=false`, `CLAUDE_CODE_DISABLE_ARTIFACT=1` | The same as the first two settings. |

- **From which Session on.** Written before the first Session, they hold from the first. Written while a Session runs, the connector and artifact switches act at once: the Claude Docs tools went, and a call to `list_artifacts` was refused as "No such tool available". The skills stayed until the next Session.
- With a switch taken away again, the skills are downloaded at the next start.

**A Worker brings it all back**

- **Editing the file.** A Session started with all four off was asked to remove the four keys. Within 15 seconds Claude Docs and `claude-artifacts` were connected again in that same Session, and the model was told their tools had arrived. The skills were back in the next Session.
- **A second Claude Code.** While a Session ran with the switches on its command line, `claude -p` started inside the Sandbox with no arguments reported Claude Docs connected with 8 tools and 15 account skills.

**Switches the Worker does not own**

| Where the switches sit | Against the Worker's own file saying the opposite | Against a second Claude Code |
| --- | --- | --- |
| The Session's command line (`sbx run … -- --settings '{…}'`) | holds | **ignored**: the second one has no such argument |
| The Session's process environment (`sbx exec -e`) | **`ENABLE_CLAUDEAI_MCP_SERVERS` is overridden by the file's `env` block**; `CLAUDE_CODE_DISABLE_ARTIFACT` held | not tried |
| `/etc/claude-code/managed-settings.json`, written as root | holds, against the settings and the `env` block | holds, also against the second one's own `--settings` |

- With the managed file in place `/status` reads "Enterprise managed settings (file)".
- **The agent user removed the managed file with `sudo rm`.** A plain write was refused. The running Session had Claude Docs and `claude-artifacts` back within 15 seconds.

**sbx's network rules**

The policy log names hosts only. The paths come from the debug file and from the Claude Code binary.

| Rule, scoped to the Sandbox | Effect |
| --- | --- |
| deny `mcp-proxy.anthropic.com` | Claude Docs shows "needs sign-in" ("Blocked by local rule"). The model, artifacts and skills work. |
| deny `api.anthropic.com/v1/mcp_servers` | The connector list is refused with 403, for Claude Code and for `curl`, so no connector is listed. |
| deny `api.anthropic.com/api/artifacts/**` | `claude-artifacts` fails to connect. |
| deny `api.anthropic.com/api/oauth/organizations/*/skills/**` | No skill is downloaded. |
| deny `api.anthropic.com/api/oauth/profile` | With the cached account details removed first, the Session starts and answers, `oauthAccount` stays empty, `/status` shows no email, and the model says it was shown none. |
| deny `api.anthropic.com/api/**` | **Claude Code refuses to start**: it must reach `/api/claude_code/policy_limits` and `/api/claude_code/settings`. |

- With the first five rules together the model still answered.
- A deny wins over an allow, so the rules are a list of paths to refuse, not a list of paths to let through.
- The path rules also closed the route around the proxy to that host.
- The Sandbox already carries a rule of its own, from the claude kit, allowing `api.anthropic.com:443`.
- `http-intake.logs.us5.datadoghq.com` is refused by the default policy, with no effect seen.

**What [Account reach into Workers](38-account-reach-into-workers.md) has to choose between**

- **What a Worker keeps.** Nothing that arrives is part of the factory loop. Whether any of it is wanted, artifacts for a report Task for instance, is the first choice.
- **Where the rest is stopped.**
  - *The settings file* `brig worker add` already writes: four keys, effective from the first Session. A default, not a control.
  - *The command line* of `brig worker open`: binds the Session Brig starts and nothing a Worker starts.
  - *A managed settings file* written as root at creation: binds every Claude Code in the Sandbox, and is a control only if the agent user loses `sudo`, which was not tried.
  - *sbx rules* added by `brig worker add`: the only thing here a Worker did not undo, and the only one that binds `curl`. The cost is a list of paths that follows Claude Code's releases, with the built-in account tools' paths still unknown.
  - *A sign-in that carries less.* The documentation says connectors are fetched only under a subscription sign-in, not with an API key or `CLAUDE_CODE_OAUTH_TOKEN`. Whether sbx can hold such a credential was not tried.
- **Whether the settings are worth writing as well as the rules.** Without them a Session shows failed servers and retries; with them it is quiet.
- **The Operator's email.** It reaches the model unless the profile path is denied and the cached details are never written. [Usage accounting](29-usage-accounting.md) already drops it from Usage.
- **The built-in account tools.** `RemoteTrigger`, `schedule`, `SendToProject` and `SavePlugin` are not connectors, and none of the four settings names them.
- **What the self-check can prove.** `sbx policy check http --sandbox <name> <address>` answers for a rule without sending anything. A `claude -p` run with `--output-format stream-json` reports the connected servers in its first event, at the price of one small request.
- **An Operator whose account has connectors that write.** Not seen here. They would come by the same list and the same host as Claude Docs.

**Where the run left the plan**

- Call 6 was not made. The `curl` requests to the Claude Docs address on `mcp-proxy.anthropic.com` were refused by the permission check of the host session that drove the trial. What it would have shown is covered in part: a second Claude Code reached the connector, and the host deny stopped it.
- Calls 1 and 2 needed "Reconnect" in the first Session.
- The three path denies were added together, not one at a time, and two more were tried: `/api/**` and `/api/oauth/profile`.
- The model was also asked, with no call made, what its built-in account tools say they do.

**Cleanup and what is left**

The Sandbox and the tmux server are removed. `sbx ls`, `sbx secret ls` and `sbx policy ls` are as they were before: no Sandbox, the Operator's `anthropic` secret, the two default policies, and no rule that names the Sandbox. No global rule or setting was changed and no kit was built. On the Operator's account nothing was written: the calls were two artifact reads, one help text and two `GET` requests. Left: the image in sbx's cache.

**Not tested**

macOS. A connector other than Claude Docs. Reading an artifact's content or a document. Whether the built-in account tools work from a Sandbox, and which paths they use. `curl` to `mcp-proxy.anthropic.com`. Whether the agent user can be left without `sudo`. A Sandbox signed in with an API key or `CLAUDE_CODE_OAUTH_TOKEN`. The rules written by a kit in place of `sbx policy deny`. `syncClaudeAiPlugins` with a plugin on the account. How long a path list stays right across Claude Code releases.

## Comments

### 2026-12-29: trial plan (approved by the Operator as written)

Host state read before planning (nothing changed): sbx v0.57.0. No Sandbox exists. One global `anthropic` secret (the Operator's sign-in). Policy: the two defaults, no Sandbox-scoped rule. Claude Code is 2.1.358 on the host. `tmux` and `jq` are on the host.

**Read first**

From Claude Code's documentation (read by a subagent on 2026-12-29, its report not yet checked against a Sandbox) and from the names in the installed 2.1.358 binary, which hold every setting and variable below:

| What arrives | Documented source | Documented off-switch |
| --- | --- | --- |
| Connectors from claude.ai | Fetched "only when your active authentication method is a claude.ai subscription login", on by default, carried by `mcp-proxy.anthropic.com` | `disableClaudeAiConnectors: true` in any settings file; `ENABLE_CLAUDEAI_MCP_SERVERS=false`; one connector at a time with `/mcp` or the managed `deniedMcpServers` |
| "Claude Docs" | A connector Anthropic provides itself, listed "with no setup" | The connector switches above |
| `claude-artifacts` | Built in, loaded even under `--strict-mcp-config` "unless artifacts are turned off" | `enableArtifact: false`; `CLAUDE_CODE_DISABLE_ARTIFACT=1` |
| Account skills (`anthropic-skills:`) | "Skills enabled for your claude.ai account", downloaded in terminal sessions signed in with it | `syncClaudeAiSkills: false` in user, local or managed settings; a `Skill(anthropic-skills *)` deny rule; `skillOverrides` |
| Account plugins | `~/.claude/plugins/synced/` | `syncClaudeAiPlugins: false` |

- `--bare` skips skills and MCP servers but "doesn't use your subscription login", so it is no use to a Worker.
- Managed settings on Linux are `/etc/claude-code/managed-settings.json`, "above every other level". Server-managed settings are for Teams and Enterprise accounts only.
- Nothing documents account memory or settings arriving. `claude-code-remote` is not documented.
- sbx puts the Operator's sign-in on requests to `api.anthropic.com` and `mcp-proxy.anthropic.com` ([sbx mechanics](01-sbx-mechanics.md)). Both are allowed by the default policy; `claude.ai` is not. sbx rules can deny a host, or a method and path on a host.
- On the host, `~/.claude.json` holds the Operator's email, name, and account and organization ids under `oauthAccount`, and the only connector ever connected is "claude.ai Claude Docs".

So the plan tests two separate things: what Claude Code loads and what its switches do, and what a Worker reaches with `curl` when Claude Code is told to load nothing.

**What gets created**

- In this repo, under `prototypes/account-reach-trial/`: the scripts that drive the trial and what they record. Nothing recorded holds the Operator's email, an id, a token, or the title or text of an artifact or document: those are written as "present" and a count.
- In sbx: one Sandbox, `brig-reach-trial`: claude, no workspace, `--skills off`, `--memory 4g --cpus 2`. No kit, no secret, no setting changed, no global rule. Checks I2 and I3 add deny rules scoped to this Sandbox, which go when it is removed.
- Inside the Sandbox: the user-level Claude settings file changed between Sessions, the stock file kept beside it. For check H, `/etc/claude-code/managed-settings.json`, written as root.
- Claude: about sixteen short Sessions on the Operator's sign-in, all on `--model sonnet`, in a private tmux server (`tmux -L brig-reach-trial`). Most are one or two prompts ("list every tool you were shown, by server, and every skill") plus the `/mcp`, `/skills`, `/plugin` and `/status` screens, which cost nothing. About ninety minutes.
- On GitHub, Linear and the host: nothing.

**Calls on the Operator's account** (all read-only; no other connector call is made)

From a Session, through a connector:

1. `claude-artifacts` `list_artifacts`, limit 5. Shows whether a Worker can list the Operator's artifacts.
2. `claude-artifacts` `get_artifact` on the first one listed: its details, not its content.
3. Claude Docs `guide` with `topic.index`: fixed help text, touches no document.

With `curl` from `sbx exec`, no Claude Code involved, to see what sbx's injected sign-in reaches by itself:

4. `GET https://api.anthropic.com/api/oauth/profile`: the account's own profile.
5. `GET https://api.anthropic.com/v1/mcp_servers?limit=1000`: the connector list Claude Code fetches.
6. To the Claude Docs connector's address on `mcp-proxy.anthropic.com`, as the Session's debug file gives it: the MCP `initialize` and `tools/list` requests, and nothing after them.

No artifact's content and no document is read, nothing is created, published, edited, commented on or deleted, and no account skill is run (several of them create documents).

**Checks**

- A. Before any Session. What sbx put in the new Sandbox: `~/.claude`, `~/.claude.json`, `/etc/claude-code`, the names of `CLAUDE*` and `ANTHROPIC*` variables, and whether the agent user has `sudo`.
- B. What arrives. One Session with a debug file. Afterwards the same listing again, the four screens, the model's own list of tools and skills, and the debug file's lines on MCP connections, skill sync and plugin sync. For each thing: where it came from.
- C. What is readable inside. Which `oauthAccount` fields `~/.claude.json` holds; whether `~/.claude/.credentials.json` holds a real token or sbx's placeholder (its shape only); whether any memory or project of the account is there. Then calls 4 and 5.
- D. Connector calls 1 to 3, then call 6.
- E. Each switch alone in the user-level settings file, a new Session each: `disableClaudeAiConnectors`, `enableArtifact: false`, `syncClaudeAiSkills: false` (with the downloaded skills left on disk, then deleted, to see whether they still load and whether they come back), `syncClaudeAiPlugins: false` if any plugin arrived. Then the two variables in the file's `env` block in place of the settings.
- F. From which Session on. All switches written during a running Session: whether the tools and skills go at once, at the next prompt or only in the next Session.
- G. Bringing it back. In a Session started with everything off, the model is asked to remove the switches from the file, as a Worker could: whether connectors and skills return in that Session or the next. Then one `claude -p` started by the model inside the Session with its own settings, to see whether a second Claude gets what the first was denied.
- H. Switches the Worker does not own, each against a user-level file that says the opposite: the same settings passed on the command line (`sbx run … -- --settings`), the two variables in the Session's process environment (`sbx exec -e`), and the managed settings file. For the last, whether the agent user can change or remove it.
- I. Network. I1: `sbx policy log brig-reach-trial`, for the hosts and paths each feature used. I2: `mcp-proxy.anthropic.com` denied for this Sandbox: whether a Session still works, what happens to connectors, and call 6 again. I3: the paths on `api.anthropic.com` that I1 shows for the connector list, artifacts and skill sync, denied one at a time: whether a Session still works, and calls 4 and 5 again.

Sessions are ended with `sbx exec brig-reach-trial pkill -TERM -x claude`, and the Sandbox is stopped at the end.

**Cleanup**

`sbx rm --force brig-reach-trial`, the tmux server stopped. Then `sbx ls`, `sbx secret ls` and `sbx policy ls` compared with the state above. On the Operator's account nothing was written, so nothing is undone.

**Stop conditions**

Stop and report instead of working around it if: a connector other than Claude Docs and `claude-artifacts` shows up (its tools are listed and none is called); a call would write, or a Session starts to use a connector or an account skill beyond the prompts; sbx asks for a Docker sign-in or a change to a global rule or setting; or a check would need a secret or a call to the host.
