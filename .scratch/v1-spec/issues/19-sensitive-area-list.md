# Sensitive Area list

Type: grilling
Status: resolved
Blocked by: 20

## Question

Which Sensitive Areas does the loop skill ship with?

[Factory loop](07-factory-loop.md) settled the mechanism: one fixed list in the skill, extended only by a repository's own agent instructions, where touching an area adds a security review and makes the Verdict "Operator reviews first". [Risky areas for autonomous changes](20-risky-areas-for-autonomous-changes.md) proposes the candidates.

- Which candidates go in, and how each is worded so a Worker recognises it from a diff.
- Whether every area does both things (adds the security review and forces the Operator's review), or some do only one.
- How the list relates to a Risk Level of high, which also forces the Operator's review.
- The Operator's test: exhaustive enough to be useful, not so exhaustive that every pull request is flagged.

The Operator's first reactions to the research, given after it reported and before this ticket was taken up:

- The additions about agent steering (files that steer agents and reviews) are good.
- "Handles user input" is rightly left out: a repository's own rules about input sanitisation should mean agents tend to get it right.
- **It is not all about risk.** The Operator also wants to see work that is architecturally interesting or novel, and changes to a data schema. So this ticket also has to decide:
  - **Already stated by the Operator: it is a separate concept from a Sensitive Area.** Risk Level and Sensitive Areas drive two things, how much Self-review a Change gets and whether the Operator reviews it. "Interesting or novel" drives only the second. That puts it beside the existing "assumption that is really a product decision" cause for a "review first" Verdict.
  - What the concept is called, and whether it and the product-decision cause are one thing or two.
  - How to word it tightly enough that a Worker does not use it on every Change. The inspiring project's author found his approver escalated too readily.
  - Whether **Sensitive Area** is still the right name once the list covers what the Operator wants to see for reasons other than risk, and whether Risk Level should stay about risk alone.

Facts from [Getting work out](09-getting-work-out.md) that bear on this:

- **The Coordinator now checks changed paths itself.** It fetches each Change's commits and refuses a Verdict of "open the pull request" when a Change touches a path that matches a path rule. Brig ships default patterns and a Repository's registration may add its own, both held in the Coordinator. This was the Operator's suggestion, with changed CI files as the example. This ticket decides the default patterns, starting from the six areas the research found recognisable from paths alone, and what the rules are called.
- **A path match is known early.** The Coordinator sees it when the implement Stage reports its commit, before Self-review starts. Whether a match also adds the security review, as a Sensitive Area declared by the Worker does, is this ticket's to decide.
- **The Coordinator also refuses "open" on the Worker's own values**: a Risk Level of high, or any Sensitive Area declared on a Change. So the causes a Worker reports as structured values are enforced, and the ones it only writes about are not.
- **It catches misjudgement only.** Workers push and open their own pull requests, so a Worker that ignores the Coordinator is not stopped ([ADR](../../../docs/adr/0007-workers-push-and-open-their-own-pull-requests.md)).
- **GitHub may enforce one area by itself.** The recommended token has no Workflows permission, and GitHub's documented behaviour is to refuse a push that changes workflow files with such a token. Not yet run ([GitHub hand-in trial](23-github-hand-in-trial.md)).

## Answer

Settled with the Operator over two rounds. Terms added to `GLOSSARY.md`: Judgement Call and Watched Path; Sensitive Area reworded. No ADR: nothing here is hard to reverse.

### Three things that bring the Operator in

- **Sensitive Area.** A kind of code or configuration where a mistake is costly or hard to spot. The Worker judges it from what a Change does. It stays about risk, and keeps its name.
- **Judgement Call.** A choice the Worker made that nothing had settled, that had a real alternative, and that later work will have to live with. This is the Operator's "interesting or novel" and the old "assumption that is really a product decision" cause, as one concept with two kinds: product and design.
- **Watched Path.** A file path pattern the Coordinator holds. It is what [Getting work out](09-getting-work-out.md) called a path rule. It is its own thing, not a Sensitive Area the Coordinator found: a Sensitive Area is the Worker's judgement of content, and a Watched Path is a mechanical check the Worker cannot talk around.

| | Who says so | Adds the security review | Forces the Operator's review |
|---|---|---|---|
| Risk Level of high | Worker | yes (from medium up) | yes |
| Sensitive Area | Worker | yes | yes |
| Watched Path | Coordinator | yes | yes |
| Judgement Call | Worker | no | yes |

The Coordinator refuses a Verdict of "open the pull request" for all four, and for a Task that was sent back before. The remaining causes (a criterion not met, a blocking finding left open, rounds exhausted) are still the Worker's to state.

### Risk Level and Sensitive Areas are independent

- Touching an area never changes the Risk Level. The skill tells the Worker not to rate a Change high merely because it touches one, since the area already brings the Operator in.
- Risk Level measures size, reach and reversibility, and still sets the code review's effort.
- A two-line edit to a workflow file is low risk in a Sensitive Area. A 900-line rewrite of core logic is high risk in none. Both reach the Operator, for different stated causes.

### Every Sensitive Area does both things

- Each area adds the security review and forces the Operator's review. There is no per-area table.
- The research judged the security review no help for one area (messages to real people) and a partial help for four. A wasted review costs a few minutes inside the Worker, and one rule is one less thing the skill and the Coordinator must agree on.

### The twelve Sensitive Areas, as the skill words them

All twelve of the research's candidates go in. Areas 6, 7 and 9 are narrowed, which removes the largest sources of noise, and area 1 is worded by behaviour.

1. **Access control.** Alters who can sign in or what a signed-in party may do: sign-in, sessions, tokens, password handling, roles, permission checks, security rules on a database or storage. A guard added, removed, moved or loosened counts; a file with "auth" in its name does not by that fact.
2. **Secrets, cryptography and security controls.** Adds or handles a credential; touches hashing, signing, encryption or random tokens; turns off certificate checking; or edits a protection already in place (sanitiser, CORS, security headers, rate limit, URL or path validator).
3. **Money.** Alters what is charged, to whom, or what is free versus paid: payment-provider calls, prices, plans, quotas, entitlements, currency arithmetic.
4. **CI and release pipeline.** Alters what runs on a pull request or what publishes: workflow files, shared actions, release configuration, and any script they call.
5. **Deployment, hosting and infrastructure.** Alters where or how the software runs: container and compose files, infrastructure-as-code, platform configuration, DNS, certificates, IAM, production environment values.
6. **Scripts that run unasked.** Code that runs on a developer's machine or in CI without being called by name: package install scripts, git hooks, `build.rs`, dev-container and editor task files, package-manager configuration. A new recipe someone has to type is not one.
7. **New dependencies and third-party code.** A package, action, base image, registry or submodule the repository did not have; vendored, binary, archived or minified code; a changed licence file. A version bump of an existing dependency is not one.
8. **Database schema and bulk data changes.** Alters stored data in place: migrations, schema files, `ALTER`, `DROP`, `TRUNCATE`, a wide `UPDATE` or `DELETE`, backfills, new cascading deletes.
9. **Messages to real people.** A new email, SMS, push notification, chat post or outbound webhook, or a change to who receives an existing one or when. Rewording an existing template is not one.
10. **Personal or confidential data going somewhere new.** User data or secrets reaching a new third party, analytics event, log line, export or stored field.
11. **Agent, review and repository rules.** Files that tell agents what to do or decide how changes are reviewed: `AGENTS.md`, `CLAUDE.md`, `.claude/`, skills, `.mcp.json`, `CODEOWNERS`, approval policy, and anything those instructions point to.
12. **Weakened verification.** Lowers the bar the Change is measured against: tests deleted or skipped, assertions loosened, snapshots regenerated in bulk, lint, type or coverage checks loosened or suppressed, hooks bypassed.

Area 6 was "Build, install and hook scripts" in the research. It is renamed because the narrowing changed what it means. A repository still extends the list only through its own agent instructions, as [Factory loop](07-factory-loop.md) decided.

### Judgement Call

- **The test.** All three must hold.
  1. **Nothing settled it.** Not the Task, its Project's plan, its Ticket, the repository's instructions, or a pattern the repository already uses. Following an existing pattern is never a Judgement Call.
  2. **There was a real alternative.** The Worker names what it chose and what it rejected. If it cannot name the rejected option, it is not one.
  3. **It outlasts the Change.** Undoing it later would mean changing more than this pull request: a first-of-its-kind structure, a new persisted or wire format, a new boundary between modules, or a behaviour users will notice and could reasonably have expected otherwise.
- **None is the normal answer.** Hard, clever or large work is not a Judgement Call by that fact; that is Risk Level.
- **The doubt rule is asymmetric.** In doubt about a Sensitive Area, declare it. In doubt about a Judgement Call, do not, and mention the choice in the Verdict's reasons, where the Operator can read it without the pull request waiting.
- **What is declared.** Per Change, a structured value: the kind (product or design), what was chosen and what was rejected, one sentence each.
- **What it does.** Any Judgement Call makes the Verdict "Operator reviews first". It adds nothing to Self-review.
- **Data schema.** A database schema change is a Sensitive Area (area 8). A new persisted or wire format is a design Judgement Call. A field added to an existing format is neither.
- **Examples.** A Task says "retry failed fetches" and the Worker adds the repository's first background job queue: design. A Task says "add an export" and the Worker decides it includes deleted items: product.
- **A repository settles its own.** Because of the first condition, a repository's agent instructions can settle a choice ahead of time, and it then stops being a Judgement Call.

### When they are declared

- Sensitive Areas and Judgement Calls both start at the plan and are add-only until the Verdict, like Risk Level, which only rises.
- The implementing session may add to them, and so may the fresh subagent that gives the Verdict. Nothing is removed.
- If an area is added after a security review ran, that review runs again on the current commit before Self-review can end.

### Watched Paths

- **Matching.** A pattern matches a file that is added, edited, deleted, or renamed from or to it, in the Change's own diff. Deletion matters: GitHub accepts a push that only deletes a workflow file ([GitHub hand-in trial](23-github-hand-in-trial.md)).
- **Known early.** The Coordinator's answer to the implement report names the patterns that matched and the files. From then on it treats the Change as one with a declared Sensitive Area: a security review result is required, and only "review first" is accepted. The same holds for a Repository's own patterns.
- **Labels.** Each default pattern carries the name of the Sensitive Area it backs up. A Repository's own pattern carries a label the Operator writes. The board can then say which pattern, which files and why.
- **Per Repository.** The host side may add patterns for a Repository and may switch off a named default for it. Only the trusted side can do either.
- **Precision first.** A match cannot be overridden, so a default is there only when it is nearly always right.

| Backs up | Default patterns |
|---|---|
| CI and release pipeline | `.github/workflows/**`, `.github/actions/**`, `.gitlab-ci.yml`, `.circleci/**`, `.buildkite/**`, `Jenkinsfile` |
| Deployment, hosting and infrastructure | `**/Dockerfile*`, `**/compose*.y*ml`, `**/docker-compose*.y*ml`, `**/*.tf`, `**/*.tfvars`, `Procfile`, `fly.toml`, `vercel.json`, `netlify.toml` |
| Scripts that run unasked | `.husky/**`, `.pre-commit-config.yaml`, `lefthook.yml`, `.npmrc`, `.yarnrc*`, `.devcontainer/**`, `.vscode/tasks.json`, `.vscode/settings.json`, `.envrc`, `**/build.rs` |
| New dependencies and third-party code | `.gitmodules`, `LICEN[CS]E*`, `COPYING*` |
| Database schema and bulk data changes | `**/migrations/**`, `**/db/migrate/**`, `**/alembic/versions/**`, `**/schema.rb`, `**/structure.sql`, `**/schema.prisma` |
| Agent, review and repository rules | `**/AGENTS.md`, `**/CLAUDE.md`, `.claude/**`, `.agents/**`, `.codex/**`, `.cursor/**`, `.mcp.json`, `**/CODEOWNERS`, `.gitattributes` |
| Secrets, cryptography and security controls | `**/.env`, `**/.env.*`, `**/*.pem`, `**/*.key` |

- **Left to the Worker's judgement on purpose.** Dependency manifests and lockfiles (a path cannot tell a new dependency from a version bump or a changed feature flag), `Makefile` and `justfile`, `*.sql`, and lint or test configuration.
- **This repository** would add `docs/agents/**`, which its `CLAUDE.md` points to and no default can know about.
- The patterns are written here as git-style globs. The exact pattern syntax is the Coordinator's interface's to fix.

### The Operator's test

"Exhaustive enough to be useful, not so exhaustive that every pull request is flagged." The research measured the unnarrowed list at 16% to 26% of commits on large repositories, with name keywords overcounting. Narrowing areas 6, 7 and 9, wording area 1 by behaviour, keeping manifests off the Watched Paths, and making "none" the normal answer for Judgement Calls are the answers to it. No rate was measured for the narrowed list.

### Considered and dropped

- **Ten areas** (merging 4 with 6, dropping 10). Twelve lines still fit in a skill, and a privacy leak is exactly what the Operator wants to see first.
- **"Interesting or novel" as a Sensitive Area, or as a reason to raise Risk Level.** It is not about risk and should not buy more Self-review.
- **Two concepts for product and design choices.** Both are a choice the Task did not settle that outlasts the Change.
- **The names Provisional Decision and Precedent.** "Decision" already means the Operator's approve, send back or reject, and Precedent does not fit the product kind.
- **A Sensitive Area raising the Risk Level, or setting a floor for it.**
- **A per-area choice of whether the security review is added.**
- **A Watched Path match recorded as a Sensitive Area.**
- **Dependency manifests and lockfiles as default Watched Paths.**
- **"Protected path" as the name.** Nothing is protected: a Worker that ignores the Coordinator can still push.

### Passed to other tickets

- **[Factory loop](07-factory-loop.md)**: the Verdict's causes change, and the plan's structured value gains Judgement Calls. See its Comments.
- **[Board](11-board.md)**: a Judgement Call is a cause to show, with its kind and its two sentences; "path rule" is now Watched Path.
- **The Coordinator's interface** (map, not yet specified): the values and checks above.
- **The host CLI and the Lead's skills** (map, not yet specified): adding Watched Paths and switching off defaults when registering a Repository, and listing them.

## Comments

- **From [GitHub hand-in trial](23-github-hand-in-trial.md)**, run on 2026-12-28. The last fact above is now run, and is only half true. With no Workflows permission GitHub refuses a push that **adds or edits** a file under `.github/workflows/`, and names the file. It **accepts a push that only deletes one**. So the token does not cover CI configuration by itself: a path rule for workflow files has to match deletions too. The refusal is per branch, so in a stack the layers below a workflow change are pushed unless the push is `--atomic`.
- **From [Coordinator interface: Worker half](31-coordinator-interface-worker-half.md).** One amendment. Failed checks and open findings are no longer only the Worker's to state: the Coordinator holds "a Change is not through" as a cause of its own and refuses "open" for it. "A criterion not met", "a blocking finding left open" and "rounds exhausted" stay the Worker's to state. Values are added with one call, `Declare`; adding an area, raising the Risk Level or marking the interface makes that Change's Self-review due again. A cause declared on a Change that a revised split drops stays on the Task. The Watched Path pattern syntax was not fixed in the Worker half and goes to [Coordinator interface: host half](32-coordinator-interface-host-half.md).
- **From [Coordinator interface: host half](32-coordinator-interface-host-half.md).** The pattern syntax is fixed: anchored globs matched against the whole path from the Repository's root, where `*` and `?` stay inside one segment, `**` crosses directories, `[CS]` is a class and case matters, with no negation, braces or escapes. The default patterns above read correctly under it. Built on `globset` behind a check that refuses `{`, `}` and `\`. Renames are read as a delete plus an add. An edit takes effect at the next implement Move and does not reach back, and a default is switched off by its pattern text. Two misses are accepted: `dir/**` does not match the bare path `dir` (a submodule there), and `?` or a class misses a non-ASCII character.
