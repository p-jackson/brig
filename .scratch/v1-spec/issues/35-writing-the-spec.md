# Writing the spec

Type: task
Status: resolved
Blocked by: 31, 32, 33, 34, 36, 38

## Question

Assemble the closed decisions into `.scratch/v1-spec/spec.md`, the map's destination, ready to be sliced into implementation tickets. Nothing is decided here: every statement in the spec comes from a closed ticket, `GLOSSARY.md` or an ADR in `docs/adr/`, and a gap found while writing becomes a new ticket, not a choice made in passing.

- The spec covers the whole system: the Coordinator, the host CLI the Operator and Lead use, the Worker CLI, the sbx kits, the factory loop skill, the board, and the herdr and external-Ticket links.
- The eight trial tickets are closed and reopened no decision. What each left untested is carried into the spec as a stated limit, macOS above all.
- The first implementation step the spec names is the skeleton [Engineering baseline](14-engineering-baseline.md) describes, including a `CLAUDE.md` that states the no-comments rule.

## Answer

Done on 2026-12-29. [The spec](../spec.md) is written, in seventeen sections, from the closed tickets, `GLOSSARY.md` and the ten ADRs. Nothing was decided while writing it. Its status is "draft" until its nine open points are settled in [Spec open points](39-spec-open-points.md).

### What the spec holds

| Section | Mainly from |
|---|---|
| 1. The system at a glance | the map, [Name](05-name.md), [Task model](06-task-model.md) |
| 2. Trust | [Trust boundary and Worker auth](08-trust-boundary-and-worker-auth.md), [Account reach into Workers](38-account-reach-into-workers.md) |
| 3. Projects, Repositories and Tasks | [Task model](06-task-model.md), [Coordinator interface: host half](32-coordinator-interface-host-half.md) |
| 4. The factory loop | [Factory loop](07-factory-loop.md), [Sensitive Area list](19-sensitive-area-list.md), [Getting work out](09-getting-work-out.md), [Coordinator interface: Worker half](31-coordinator-interface-worker-half.md) |
| 5. Workers and Sandboxes | [Worker provisioning](10-worker-provisioning.md), [Sandbox reuse](16-sandbox-reuse.md), [Provisioning leftovers](26-provisioning-leftovers.md) |
| 6. The Coordinator | [Engineering baseline](14-engineering-baseline.md), [Telling the Operator](25-telling-the-operator.md), [Usage accounting](29-usage-accounting.md) |
| 7. The Coordinator's interface | the two interface halves and [Interface limits and refusals](33-interface-limits-and-refusals.md), with its tables as they stand |
| 8. The host CLI, 9. The Worker CLI, 10. Skills | [Host CLI and the Lead's skills](34-host-cli-and-lead-skills.md) |
| 11. The board | [Board](11-board.md) with its eight later comments |
| 12. herdr | [herdr integration](12-herdr-integration.md) |
| 13. External Tickets | [External Tickets](13-external-tickets.md) |
| 14. Engineering baseline | [Engineering baseline](14-engineering-baseline.md) |
| 15. Stated limits | the ten trial tickets |
| 16. The first implementation step | [Engineering baseline](14-engineering-baseline.md) |
| 17. Open points | found while writing |

### How it was written

- **Later answers win.** Many closed tickets were amended by comments from later ones. The spec states the amended position: Moves and six Stages, `brig worker open --loop` in place of `/brig-work loop`, Watched Paths in place of path rules, the pane lock as a held call, Attachments counted for each Claim, and so on.
- **Reasons stay in the tickets.** The spec leaves out options that were dropped and facts that were looked up, and each section links the tickets it came from.
- **Ten trials, not eight.** This ticket's question was written before [Hook trial](36-hook-trial.md) and [Account reach trial](37-account-reach-trial.md) ran. All ten are carried into "Stated limits".
- **macOS.** Only four trial tickets name macOS as untested, and only two name the host as Linux x86_64. All ten ran on the one machine, so the spec states the limit for all of them.
- **The trial tickets were read by a subagent**, which listed for each what was left untested and the facts an implementation must respect, with line numbers. [Its extraction](../research/trial-limits.md) is kept as a reading aid. It was not checked line by line, and the tickets remain the source.
- **A second subagent checked sections 2 to 6** against their source tickets after the spec was assembled. It found no contradiction of a ticket's final position and seven smaller things, all taken in: one rule narrowed by mistake (every Attachment opens with a summary, not only a Worker's), two sentences that said more than their source, three rules left out (the reset for a Worker with no Repository, `recreate` refusing while a Task is held, no suppression of Alerts when the board is open), and one rule that became the ninth open point. Sections 7 to 14 are close to the tickets' own tables and lists and were not checked this way.

### What the trials disagree on

Noted by the extraction, and none of it touches a decision.

- Claude Code's exporter took the direct path over `http/protobuf` ([Usage trial](27-usage-trial.md)) and sbx's forward proxy over gRPC ([Usage export trial](30-usage-export-trial.md)). The second is the door v1 uses.
- [Wire protocol trial](21-wire-protocol-trial.md) and [gRPC trial](28-grpc-trial.md) read `Host` or `:authority` to tell the proxy path from the direct one. [Usage export trial](30-usage-export-trial.md) saw both carry the same value. The spec says the listener cannot tell them apart.
- [GitHub hand-in trial](23-github-hand-in-trial.md) says a Sandbox runs for as long as a Session does. [Provisioning trial](22-provisioning-trial.md) saw a Claude whose `sbx run` had been signalled killed about 30 seconds later. The spec states both: an idle interactive Session keeps its Sandbox up, and a Claude left behind does not.

### Open points

Nine gaps, none settled here, all in [Spec open points](39-spec-open-points.md): where the Verdict Stage sits on the board and which Stage a Task with several Changes shows; the names of five settings; `brig-worker`'s exit codes; whether a release takes a reason; whether the self-check reads `origin`; whether `brig worker list` shows "port taken"; the exact words of an Alert; four small values no ticket fixes; and what holds a Worker to "review first" on the new Verdict after a failed push dropped an approval.

### Passed to other tickets

- **[Spec open points](39-spec-open-points.md)** (new, grilling): the nine gaps. Each answer is written into the spec.

## Comments
