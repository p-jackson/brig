# Account reach into Workers

Type: grilling
Status: resolved
Blocked by: 37

## Question

Decide what of the Operator's Claude account a Worker's Session may use, and what Brig does to keep the rest out. [Account reach trial](37-account-reach-trial.md) says what arrives in a Sandbox (account skills, connectors, possibly more), what each can do, and what switches it off.

What closed tickets have already put here:

- **The adversary is a steered or misbehaving Worker**, and Worker text is labelled, not filtered. A Worker's reach is a fixed list: its own Coordinator port, its Repository's token, and a read-only Linear key for a team. ([Trust boundary and Worker auth](08-trust-boundary-and-worker-auth.md), [Getting work out](09-getting-work-out.md), [External Tickets](13-external-tickets.md))
- **`brig worker add` merges into the Sandbox's user-level Claude settings file**, which the Worker can edit. A hook written there is "not a control". ([Worker provisioning](10-worker-provisioning.md), [Coordinator interface: Worker half](31-coordinator-interface-worker-half.md), [Hook trial](36-hook-trial.md))
- **Nothing is configured per Repository**, and the reviews a Worker runs are Claude Code's built-ins plus one skill of Brig's. ([Factory loop](07-factory-loop.md))
- **The settings that switch account reach off all work, and a Worker undoes each of them**; only sbx rules scoped to the Sandbox held, and they also bind `curl`, which sbx signs in as the Operator. The agent user has `sudo`. ([Account reach trial](37-account-reach-trial.md))

To decide:

- Which of the arriving skills and connectors a Worker keeps, if any.
- Where the rest is stopped: the settings file, sbx's network policy, or both, and whether that is a control or only a default.
- Whether the self-check in `brig worker add` proves it.
- What the spec says to an Operator whose account has connectors that can write.
- Whether the Operator's email may reach the model, since it does unless the profile path is denied.
- What is done about Claude Code's built-in tools that act on the account (cloud scheduled tasks, Projects, plugin upload), which no connector setting names, and whether a further trial is needed to find their paths.

## Answer

Settled with the Operator on 2026-12-29 in two rounds. No glossary change and no ADR.

**In short.** A Worker has the Operator's whole Claude account, as sbx and Claude Code deliver it, and Brig neither narrows nor checks that. It is an accepted risk, and the spec says so in plain words. The one thing Brig adds is an instruction in the `brig-work` skill about where work is handed in.

### What a Worker keeps

Everything that arrives when a Session opens: the account skills, the Claude Docs connector, the artifacts server, the plugin marketplaces, and Claude Code's built-in tools that act on the account (`RemoteTrigger` and `schedule`, `SendToProject`, `SavePlugin`). The Operator's reasons:

- What arrives on this account is Anthropic's own and comes with Claude Code. It is not Brig's to remove.
- A Sandbox signed in as the Operator is how sbx works.
- Brig must not interfere with how the Operator's Max account sign-in works.

Anything the Operator later adds to the account (a connector for mail or a drive, a skill of their own) arrives in every Worker by the same route.

### What Brig does about it: nothing

"Whatever sign-in the Operator has set up in sbx. Brig does nothing about it and checks nothing" ([Worker provisioning](10-worker-provisioning.md)) now covers the whole account.

- `brig worker add` writes none of the four settings (`disableClaudeAiConnectors`, `enableArtifact`, `syncClaudeAiSkills`, `syncClaudeAiPlugins`) and neither of the two variables.
- No sbx rule is added for an Anthropic host or path, for the Sandbox or globally.
- `brig worker open` passes no switch on the Session's command line. No managed settings file is written.
- The agent user keeps `sudo`. Workers install packages for a Repository's checks, and sbx ships the agent user this way.
- The self-check proves nothing about account reach.
- The built-in account tools are left as they are. Their paths are not looked for, and no further trial is run.
- The Operator's account email and name reach the model. Commits already carry the Operator's git name and email ([Getting work out](09-getting-work-out.md)), and Usage still drops the account email ([Usage accounting](29-usage-accounting.md)).
- Brig never lists the account's connectors and never warns about them, including ones that write.
- No narrower sign-in is set up or tried.

### One instruction in the `brig-work` skill

The main file, which every Session reads, gains this:

> Use any skill or connector the work needs. Hand work in only through `brig-worker`. Leave nothing on the account that outlasts the Session: no published artifact or document, no cloud scheduled task.

- **Why.** Both account servers bring their own instructions into a Session, and the artifacts one tells Claude to publish finished work that is meant for other people. A Worker on a report Task could publish its report on the Operator's account in place of an Attachment, and a Worker waiting for a Decision could create a cloud scheduled task to check back.
- **An instruction, not a control.** It removes nothing and touches no sign-in. It keeps an honest Worker's output on the board and does nothing against a steered Worker.

### What the spec says

In its trust section, as part of a Worker's reach:

> A Session is signed in as the Operator, and sbx signs every request a Sandbox sends to Anthropic. Whatever the account offers Claude Code, a Worker has: account skills, connectors, artifacts, cloud scheduled tasks, the profile. Brig neither narrows nor checks this. An Operator who wants a Worker to have less takes it off the account, or signs sbx in with another account.

What [Account reach trial](37-account-reach-trial.md) left untested stays untested and is carried as a stated limit: a connector other than Claude Docs, whether the built-in account tools work from a Sandbox, macOS.

### Looked up during this ticket

From Claude Code's documentation on 2026-12-29 (read by a subagent, nothing run), kept in case the choice is revisited:

- `claude setup-token` prints a one-year token for `CLAUDE_CODE_OAUTH_TOKEN` that "authenticates with your Claude subscription" and "can't establish Remote Control sessions or fetch claude.ai connectors". Nothing says whether skill sync, artifacts, cloud scheduled tasks, `SendToProject` or `SavePlugin` work under it.
- sbx's `anthropic` secret is the OAuth sign-in or an API key sent as `x-api-key` ([sbx mechanics](01-sbx-mechanics.md)), so holding a setup token would probably need a custom secret.
- A bare tool name in `permissions.deny` "removes the tool from Claude's context entirely". There is no other documented switch for `RemoteTrigger`, `SendToProject` or `SavePlugin`; the last two are not in the tools reference at all.
- No single switch leaves the subscription sign-in with inference only. `--bare` does not use the subscription sign-in, and `CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC` covers updates and telemetry.
- Inference is documented as the `/v1/messages` prefix on `api.anthropic.com`. Cloud scheduled tasks are fired at `api.anthropic.com/v1/claude_code/routines/<id>/fire`. No host or path is documented for skill sync, plugin sync, Projects or what `RemoteTrigger` itself calls.
- Nothing documented keeps the account email from the model.

### Considered and dropped

- **sbx rules scoped to the Sandbox**, the only thing the trial saw hold against a Worker: a list of paths to refuse that follows Claude Code's releases, with the built-in tools' paths unknown, and it narrows the sign-in the Operator wants left alone.
- **The four settings as a quiet default**: they remove what the Operator wants kept.
- **A managed settings file, with `sudo` taken from the agent user**: untried, works against sbx, and binds only Claude Code while `curl` stays signed in.
- **A setup token in place of the subscription sign-in**: changes how the account signs in.
- **`permissions.deny` for the built-in account tools**: a default a Worker edits away, and a removal all the same.
- **A warning from `brig worker add` when the account has connectors**: Brig would be making calls on the account.
- **Denying the profile path to keep the email out**: the git email is in every clone already.
- **A trial to find the built-in tools' paths**: nothing would be done with the result.
- **An ADR**: the choice is cheap to reverse, since Sandbox-scoped rules can be added later without changing anything else.

### Passed to other tickets

- **[Writing the spec](35-writing-the-spec.md)**: the trust section's paragraph above, the instruction in the `brig-work` main file, and the untested items as stated limits.
- **[Trust boundary and Worker auth](08-trust-boundary-and-worker-auth.md)**, **[Worker provisioning](10-worker-provisioning.md)** and **[Host CLI and the Lead's skills](34-host-cli-and-lead-skills.md)**: a comment on each.

## Comments

### 2026-12-29: round 1, settled with the Operator

- **What a Worker keeps.** Put as "nothing of the account". The Operator: what arrives is likely just Claude's built-ins, and Brig should not try to remove it.
- **The bar.** Put as "a credential Brig narrows with a control wherever sbx gives one". The Operator: Brig should not try to limit this, it is the way sbx works, and Brig is not to interfere with how the Max account's sign-in works.
- **`sudo` stays.** Accepted as put.

### 2026-12-29: round 2, settled with the Operator

All four accepted as put: Brig does and checks nothing, with the four consequences listed; one instruction in the `brig-work` skill; the trust section's paragraph and the correcting comments; no ADR and no glossary change.
