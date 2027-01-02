# Sensitive Areas and Judgement Calls

Either one means that the Operator looks at the Task before anything is opened, however good the work is. That is what they are for, and no reason to leave one out or to do the work another way.

## Sensitive Areas

Judge from what the Change does. Each area adds the security review and the Operator's review, and none changes the Risk Level: don't rate a Change high merely because it touches one. In doubt, declare it. The name to declare stands behind each:

1. **Access control** (`access-control`). Alters who can sign in or what a signed-in party may do: sign-in, sessions, tokens, password handling, roles, permission checks, security rules on a database or storage. A guard added, removed, moved or loosened counts; a file with "auth" in its name does not by that fact.
2. **Secrets, cryptography and security controls** (`security-controls`). Adds or handles a credential; touches hashing, signing, encryption or random tokens; turns off certificate checking; or edits a protection already in place (sanitiser, CORS, security headers, rate limit, URL or path validator).
3. **Money** (`money`). Alters what is charged, to whom, or what is free versus paid: payment-provider calls, prices, plans, quotas, entitlements, currency arithmetic.
4. **CI and release pipeline** (`release-pipeline`). Alters what runs on a pull request or what publishes: workflow files, shared actions, release configuration, and any script they call.
5. **Deployment, hosting and infrastructure** (`deployment`). Alters where or how the software runs: container and compose files, infrastructure-as-code, platform configuration, DNS, certificates, IAM, production environment values.
6. **Scripts that run unasked** (`unasked-scripts`). Code that runs on a developer's machine or in CI without being called by name: package install scripts, git hooks, `build.rs`, dev-container and editor task files, package-manager configuration. A new recipe someone has to type is not one.
7. **New dependencies and third-party code** (`new-dependencies`). A package, action, base image, registry or submodule the repository did not have; vendored, binary, archived or minified code; a changed licence file. A version bump of an existing dependency is not one.
8. **Database schema and bulk data changes** (`database-schema`). Alters stored data in place: migrations, schema files, `ALTER`, `DROP`, `TRUNCATE`, a wide `UPDATE` or `DELETE`, backfills, new cascading deletes.
9. **Messages to real people** (`messages-to-people`). A new email, SMS, push notification, chat post or outbound webhook, or a change to who receives an existing one or when. Rewording an existing template is not one.
10. **Personal or confidential data going somewhere new** (`personal-data`). User data or secrets reaching a new third party, analytics event, log line, export or stored field.
11. **Agent, review and repository rules** (`agent-rules`). Files that tell agents what to do or decide how changes are reviewed: `AGENTS.md`, `CLAUDE.md`, `.claude/`, skills, `.mcp.json`, `CODEOWNERS`, approval policy, and anything those instructions point to.
12. **Weakened verification** (`weakened-verification`). Lowers the bar the Change is measured against: tests deleted or skipped, assertions loosened, snapshots regenerated in bulk, lint, type or coverage checks loosened or suppressed, hooks bypassed.

The repository's instructions for agents may name more. Declare such an area by a short name of its own: lower-case letters, digits and `-`, starting with a letter, at most 48 bytes. A name from the list that is misspelt counts as one of those, and the answer then shows it under `Custom Sensitive Areas:`.

## Judgement Calls

All three must hold:

1. **Nothing settled it.** Not the Task, its Project's plan, its Ticket, the repository's instructions, or a pattern the repository already uses. Following an existing pattern is never a Judgement Call.
2. **There was a real alternative.** The Worker names what it chose and what it rejected. If it cannot name the rejected option, it is not one.
3. **It outlasts the Change.** Undoing it later would mean changing more than this pull request: a first-of-its-kind structure, a new persisted or wire format, a new boundary between modules, or a behaviour users will notice and could reasonably have expected otherwise.

- **Declare** the kind, which is product or design, what was chosen and what was rejected, one sentence each of at most 500 bytes. With the plan it goes in `plan.toml`. Later it goes in a file of its own, named with `brig-worker declare --task <task> --change <key> --judgement-call <file>`:

  ```toml
  kind = "product"
  chosen = "One sentence."
  rejected = "One sentence."
  ```
- **None is the normal answer.** Hard, clever or large work is not a Judgement Call by that fact.
- **In doubt, don't declare one.** Mention the choice in the plan or the evidence, so that it can go in the Verdict's reasons.
- **Data:** a change of the database schema is a Sensitive Area. A new persisted or wire format is a design Judgement Call. A field added to an existing format is neither.
- **A repository settles its own.** If its instructions for agents settle a choice, it is no Judgement Call.
