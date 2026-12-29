# Risky areas for autonomous changes

Type: research
Status: resolved

## Question

Which kinds of code change should always be seen by a human before an autonomous coding agent's pull request is opened?

[Factory loop](07-factory-loop.md) decided that the loop skill carries one fixed list of Sensitive Areas. A change that touches one gets a security review added to its Self-review and a Verdict of "Operator reviews first". A repository can extend the list only through its own agent instructions. The starting list is the one the inspiring project used: money, access or identity; deploy, CI or hosting; a schema change, sent email, production data or a new dependency.

The Operator's test for the list: exhaustive enough to be useful, but not so exhaustive that every pull request is flagged.

- What published guidance says should be gated for autonomous or semi-autonomous coding agents (agent vendors' own documentation on permissions and unattended modes, security bodies' guidance on agentic systems and on the software supply chain, engineering-practice guides on what needs a second reviewer).
- What large projects protect in practice (for example the paths their code-owner rules and required-review rules single out).
- Which incidents involving coding agents or automated changes point at an area the starting list misses.
- For each candidate area: a plain description, how a Worker could recognise it from a diff (paths, file types, content), and a rough sense of how often it would fire on ordinary work.
- Which candidates were considered and set aside for firing too often to be useful.

The answer should end in a proposed list, short enough to hold in a skill's instructions.

## Answer

Findings: [Sensitive Areas: which changes the Operator should always see first](../research/risky-areas-for-autonomous-changes.md). Each claim there is marked verified (with its URL), inferred, measured or not found.

- No published source gives a ready-made list. Agent vendors gate actions at run time (deploy, delete, force-push) and large projects gate paths through code-owner rules; the proposed list maps both onto what a Worker can see in a diff.
- The starting list holds up. Every item is backed by a vendor default or a large project's review rule. "Sends email" and "money" have the least support: no incident was found for either.
- The starting list misses three things the evidence supports strongly: files that steer agents and reviews (`AGENTS.md`, `.claude/`, `CODEOWNERS`, `.mcp.json`), weakened verification (deleted or skipped tests, loosened checks), and secrets together with existing security controls.
- Agent and review files matter more in Brig than elsewhere, because a repository's own agent instructions are the only way to extend the list. A Worker that edits them changes the rules for every later Worker.
- Opening a pull request is what triggers CI, and CI runs the workflow from the pull request's own branch. So CI configuration and the scripts CI calls are the clearest case for review before opening, not after.
- Measured on three large public repositories with path and file-name stand-ins, the proposed list matched 16% to 26% of non-bot commits, and its path-only areas 11% to 16%. Access control and dependencies contribute most. These are rough: stand-ins overcount on names and cannot see content.
- Set aside for firing too often: handles user input, adds or changes an API endpoint, adds a database query, touches any test, touches any configuration file, any version bump. Set aside as Risk Level inputs instead: breaking interface changes, user-visible changes, size, concurrency. The full table with reasons is in the findings.
- Six of the areas (4, 5, 6, 7, 8, 11) can be recognised from file paths alone, so they could be checked without relying on the Worker's judgement. Areas 1, 2, 10 and 12 need the diff's content and are untested.
- Not established: a published base rate for any area, a primary source for the Replit database incident, and the cause of the December 2025 AWS event, which Amazon disputes.
- Proposed list, for [Sensitive Area list](19-sensitive-area-list.md) to decide on:
  1. **Access control**: sign-in, sessions, tokens, roles, permission checks, database or storage security rules.
  2. **Secrets, cryptography and existing security controls**: credentials in the diff, crypto code, certificate checking, sanitisers, security headers, rate limits.
  3. **Money**: payments, billing, pricing, what is free versus paid.
  4. **CI and release pipeline**: workflow files, shared actions, publish configuration.
  5. **Deployment, hosting and infrastructure**: Dockerfiles, infrastructure-as-code, platform configuration, DNS, IAM.
  6. **Build, install and hook scripts**: Makefiles, package install scripts, git hooks, editor and dev-container configuration.
  7. **Dependencies and third-party code**: a new package, action, base image or registry; vendored, binary or minified code; licence files.
  8. **Database schema and bulk data changes**: migrations, schema files, destructive SQL, backfills.
  9. **Messages to real people**: email, SMS, push, outbound webhooks.
  10. **Personal or confidential data going somewhere new**: a third party, analytics, logs, an export.
  11. **Agent, review and repository rules**: `AGENTS.md`, `CLAUDE.md`, `.claude/`, `.agents/`, `.mcp.json`, skills, `CODEOWNERS`, approval policy.
  12. **Weakened verification**: tests deleted or skipped, assertions loosened, lint or type checks suppressed.
