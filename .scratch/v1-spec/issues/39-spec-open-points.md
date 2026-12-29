# Spec open points

Type: grilling
Status: resolved

## Question

[Writing the spec](35-writing-the-spec.md) assembled [the spec](../spec.md) from the closed tickets and found nine places where no ticket gives an answer, or where two disagree. Each is small. Settle each with the Operator, write the answer into the spec, and take its line out of the spec's "Open points" section. An answer of "the implementing ticket chooses" is a fine answer; it is then said in the spec.

1. **Where the Verdict Stage sits on the board, and which Stage a Task shows.**
   - [Coordinator interface: Worker half](31-coordinator-interface-worker-half.md) gives a pull-request Task six Stages. [Board](11-board.md) has five kanban columns (Plan, Implement, Checks and Self-review, Waiting for you, Opening), and [the round 2 prototype](../prototypes/board/round-2.html) has the same five. Which column holds a Task in the Verdict Stage?
   - A Worker may build a whole stack before it checks any of it, so a Task's Changes can stand at different Stages. The claimed state is "shown with its Stage", and a card shows "the Change and round". Which Stage and which Change does a Task show then?
2. **The names of five settings.** [Interface limits and refusals](33-interface-limits-and-refusals.md) names five keys of `config.toml`. What are the keys, and the units, for the Alert command, the command that opens the browser, the time after which a Worker counts as silent, the age at which ended Tasks are folded, and the Linear workspace name?
3. **`brig-worker`'s exit codes.** [Interface limits and refusals](33-interface-limits-and-refusals.md) passed them to [Host CLI and the Lead's skills](34-host-cli-and-lead-skills.md), which fixed the first line of the output and what `check-in` exits with, and nothing for the other commands.
4. **A reason on release.** The table of host-side caps in [Interface limits and refusals](33-interface-limits-and-refusals.md) lists a "reason on cancel, reject or release". [Coordinator interface: host half](32-coordinator-interface-host-half.md) gives cancel and reject an optional reason and none to release, and `brig task release <id>` has no `--reason`. Does a release take a reason?
5. **Whether the self-check reads `origin`.** [GitHub hand-in trial](23-github-hand-in-trial.md) found that a token with too few permissions fails misleadingly, and suggested in a comment on [Worker provisioning](10-worker-provisioning.md) that the self-check in `brig worker add` try a read of `origin` and say what the token lacks. [Provisioning leftovers](26-provisioning-leftovers.md) confirmed three other rules from that trial and not this one.
6. **Whether `brig worker list` shows "port taken".** [Interface limits and refusals](33-interface-limits-and-refusals.md) passed it on as a standing in `brig worker list`. [Host CLI and the Lead's skills](34-host-cli-and-lead-skills.md) put it in `brig status`, and the board shows it; the list is not mentioned.
7. **The exact words of an Alert.** [Telling the Operator](25-telling-the-operator.md) left them to the spec, with a table of titles and of what each body may contain. The spec repeats the table. Are the titles final, and how is the body joined and cut?
8. **Values no ticket fixes.** How many quick exits make `brig worker open --loop` give up; the length an Alert's text is cut to; the range each Usage number must fall in; the pauses `brig-worker` grows between retries. Fixed here, or left to the implementing tickets?
9. **A new Verdict after a failed push.** [Getting work out](09-getting-work-out.md) says that when a failed push needs new commits, the new Verdict "returns to the Operator if the first one did". [Coordinator interface: Worker half](31-coordinator-interface-worker-half.md) gives the mechanism (an implement Move in the open Stage drops the accepted Verdict and any approval) and does not repeat the rule. The "sent back before" mark does not cover it. Does the Coordinator hold the Task to "review first" after an approval was dropped this way, is it a rule of the skill only, or is the rule dropped?

## Answer

Settled with the Operator on 2026-12-29 in one round: all ten recommendations accepted as put. Each answer is written into [the spec](../spec.md) and the spec's "Open points" section is gone. No glossary change and no ADR.

### 1. The Verdict Stage on the board, and which Stage a Task shows

- **No sixth column.** A Task in the Verdict Stage sits under Checks and Self-review, and its card reads "Verdict" where the Change and round would be. The Stage lasts one subagent's run and leaves for Opening or Waiting for you.
- **The Stage a claimed pull-request Task shows** is worked out from what the Coordinator holds, by one function that the board, the host CLI and `--json` share:
  - plan, until a plan Move is accepted; open, in the open Stage;
  - Verdict, when every Change is through;
  - otherwise the lowest Change of the stack that is not through, at its own Stage: implement until it has a current implement Move, checks until checks passed or found none on its head, Self-review until it is through. The card shows that Change's key and round.
- **Exception.** A Task that was sent back, with no Move accepted since, shows implement with a "sent back" mark. Its Changes would otherwise all still be through, and it would read as Verdict.
- **Known cost.** A Worker that builds a whole stack before checking any of it reads as "checks" on the lowest Change while it builds the ones above. The skill works one Change at a time.

### 2. The five settings

Flat keys with the unit in the name, like the five that were already named.

| Key | Default | Form |
|---|---|---|
| `alert_command` | `["notify-send", "{title}", "{body}"]`, an `osascript` call on macOS | List of strings; `[]` turns Alerts off |
| `browser_command` | `["xdg-open"]`, `["open"]` on macOS | List of strings; the URL is added as the last argument |
| `silent_after_minutes` | `15` | Whole minutes, at least 10, twice the check-in hook's 5 minutes |
| `fold_ended_after_days` | `14` | Whole days, at least 1 |
| `linear_workspace` | none | The name as it appears in `linear.app/<name>/` |

The "no check-in for 15 minutes" of an Alert follows `silent_after_minutes`.

### 3. `brig-worker`'s exit codes

The host CLI's four and one more: 0 accepted, 1 refused, 2 bad usage (a TOML file that does not parse included), 3 Coordinator not reachable after the retries, 4 no longer held.

- **Why a code for "no longer held".** It is an ordinary answer on the wire, but the Worker must stop. A code of its own stops a chain such as `implement … && checks …`, and the Bash tool shows a failure.
- `wait` exits 0 for every answer, "nothing yet" included. `check-in` keeps what [Host CLI and the Lead's skills](34-host-cli-and-lead-skills.md) fixed.

### 4. A reason on release

Yes, optional, as for cancel and reject: `brig task release <id> [--reason <text>]`, an optional field on `ReleaseTask` of at most 2,000 bytes, an optional box beside the board's release. It is kept on the record of host-side changes. The Worker is told only "released".

### 5. The self-check reads `origin`

Yes. For a Repository on `github.com` that has a token, step 8 of `brig worker add` also runs `git ls-remote origin HEAD` inside the Sandbox.

- Any failure fails the step and rolls back like any other, with git's own output and a line naming the permissions the token needs: Contents and Pull requests, each read and write.
- It tests no write, so a token that reads but cannot push is found at the first push.

### 6. "Port taken" in `brig worker list`

Yes. A Worker's standing is one field from one function, shown by `brig worker list` (and its `--json`), `brig status` and the board: pending, port taken with the port number, or live.

### 7. The words of an Alert

The four titles are final and never cut. The body's parts are joined with ` · ` in the table's order, and the causes with `, `.

- Control characters are removed from each part first.
- The Task title is cut to 80 characters, ending in `…`.
- At most three causes are named, followed by "and N more".
- The whole body is cut to 240 characters, ending in `…`.

### 8. Values no ticket fixed

Fixed here as constants in the code, so that the implementing tickets decide nothing.

- **`brig worker open --loop` gives up** after 3 Sessions in a row that each ended within 60 seconds while the Task is still held. It prints why and exits with a failure; the Task stays held.
- **Alert text** is cut as in point 7.
- **Usage numbers:** a token count from 0 to 100,000,000, the duration from 0 to 3,600,000 ms, the price estimate from 0 to 1,000 USD.
- **`brig-worker`'s retry pauses:** 1, 2, 4 and 8 seconds, then 15 seconds each time, until the 90 seconds are up.

### 9. A new Verdict after a failed push

The Coordinator holds the rule.

- **Dropping an approval marks the Claim.** An implement Move in the open Stage that drops an approval sets an "approval dropped" mark, and "an approval was dropped" becomes a tenth cause, one the Coordinator states itself. From then on only "review first" is accepted for that Claim.
- **Why.** An approval covers exactly the commits the Verdict named, and the new commits are ones the Operator never approved. When the first "review first" rested only on a cause the Worker stated, nothing else the Coordinator holds would refuse "open".
- **A release wipes the mark**, as it does "sent back before". `GetTask` tells the Worker of it in the Task's standing.
- **Dropping an unattended "open" Verdict marks nothing.** The new Verdict is judged afresh.

### Considered and dropped

- **A sixth kanban column for the Verdict Stage**: it would nearly always be empty.
- **Showing the Change of the latest Move**: it needs a guess at which Change comes next, where the chosen rule reads only the current standing.
- **Exit 0 for "no longer held"**: a chain of commands would carry on.
- **The failed-push rule as a rule of the skill only, or dropped**: a steered Worker could open commits the Operator never approved.
- **An ADR**: none of the ten is hard to reverse.

### Passed to other tickets

A comment on each ticket an answer amends: [Getting work out](09-getting-work-out.md), [Worker provisioning](10-worker-provisioning.md), [Board](11-board.md), [Sandbox reuse](16-sandbox-reuse.md), [Telling the Operator](25-telling-the-operator.md), [Usage accounting](29-usage-accounting.md), [Coordinator interface: Worker half](31-coordinator-interface-worker-half.md), [Coordinator interface: host half](32-coordinator-interface-host-half.md), [Interface limits and refusals](33-interface-limits-and-refusals.md) and [Host CLI and the Lead's skills](34-host-cli-and-lead-skills.md).

## Comments

### 2026-12-29: one round, settled with the Operator

Ten questions were put, the first point split in two. The Operator accepted all ten as recommended.
