# The software-factory skill: how the original works

Research for ticket [03](../issues/03-software-factory-skill.md). Researched 2026-12-27.

## Sources and how to read the citations

All primary. Nothing from the repo was executed or installed; files were only read.

| Tag | Source | Notes |
|---|---|---|
| **V1** | `src/software-factory-claude-code/` at commit `13f309a` | The directory the ticket names, and the one the video builds. Base URL: `https://github.com/zazencodes/zazencodes-season-3/blob/13f309a433d2f382f02e58ccf3f9fd026a7076e3/src/software-factory-claude-code/` |
| **V2** | `src/software-factory-claude-code-v2/` at the same commit | A sibling directory the ticket does not name. The author's rewrite, added 2026-10-22, last changed 2026-11-03. Base URL: `https://github.com/zazencodes/zazencodes-season-3/blob/13f309a433d2f382f02e58ccf3f9fd026a7076e3/src/software-factory-claude-code-v2/` |
| **VID** | https://www.youtube.com/watch?v=ctoaIC4LHmI, "Build Your Own AI Software Factory with Claude Code", ZazenCodes, published 2026-10-07, 28:02 | Description and the English auto-generated captions were both retrieved. Timestamps are accurate to about 30 seconds. Captions are machine-made, so quotes may contain small transcription errors. |

A citation such as `V1 SKILL.md:33-35` means lines 33 to 35 of `.claude/skills/factory/SKILL.md` under the V1 base URL (append the path and `#L33-L35`). Full paths are given the first time a file appears.

Every file in both directories was read except the two PNG images and the GPLv3 `LICENSE` text in V2.

Status marks: **[V]** verified in the cited source. **[I]** inferred from the source, not stated in it. **[NF]** looked for and not found.

### Read this first: there are two versions

- The video and the ticketed directory are **V1**: one skill, seven subagents, markdown files, no scripts, no hooks. **[V]** (VID description links the V1 directory; V1 `README.md:7-10`)
- V1's README opens by pointing at **V2**, which "works through your GitHub issues, runs several jobs at once, gates every build with your own checks, and merges through PRs". **[V]** (V1 `README.md:3-5`)
- V2 moves state changes out of the prompt and into three scripts, which is the direction our design is already heading. Sections below describe V1 first, then say what V2 changed. V2's own change table is in section 9.
- **Both versions merge without a human when the approver agent says APPROVE.** V1 merges locally into `main`; V2 runs `gh pr merge`. Our "never auto-merge" rule departs from both.

## Stage diagram (V1)

```
/factory <feature>            (or /factory next: take first unchecked backlog line)
      |
      v
[create job]   mkdir factory/jobs/NNN-slug (atomic claim), write job.json stage=spec
      |        git worktree add -b factory/<id> ../<repo>-factory/<id> main; run repo setup
      v
[spec]         subagent spec-writer (opus) --> spec.md            exit: spec.md exists
      |
      v
[build]        subagent builder (opus), named builder-<id> --> commits + build.md
      |          first line STATUS: READY   --> review round N
      |          first line STATUS: BLOCKED --> needs-human
      v
[review N]     4 subagents in ONE message, in parallel, each writes round-N/review-<lens>.md
      |          security (opus) | ux (sonnet) | ui (sonnet) | code (sonnet)
      |        WAIT FOR ALL four files; first line VERDICT: PASS | CHANGES
      |          all PASS                      --> approve
      |          any CHANGES, resumes left     --> SendMessage to the SAME builder, back to [build]
      |          any CHANGES, none left (N=3)  --> orchestrator writes decision.md ESCALATE --> needs-human
      v
[approve]      subagent approver (opus) --> decision.md, first line APPROVE | ESCALATE
      |          APPROVE  --> [merge]
      |          ESCALATE --> needs-human
      v
[merge]        only if main checkout is clean and on main:
               git merge --no-ff factory/<id>; git worktree remove; git branch -d   --> merged
               otherwise (dirty checkout, or merge conflict)                        --> needs-human

[needs-human]  branch and worktree kept. Human runs:
                 /factory approve <id>         --> [merge]
                 /factory rework <id> <note>   --> rework-k.md, FRESH builder, fresh round budget --> [build]
```

`job.json` `stage` values: `spec`, `build`, `review`, `approve`, `merged`, `needs-human`. **[V]** (V1 `SKILL.md:83-84`)

## 1. The loop: stages, entry and exit conditions, and what drives each

One skill drives everything. The Claude Code session that runs `/factory` "becomes the orchestrator"; it spawns each agent and reads only the first line of each agent's file to decide the next move. **[V]**

> "You are the orchestrator for one job. You run the loop below, spawn every agent, and are the only writer of your job's `job.json`. You never write code, specs, reviews or decisions yourself." (V1 `.claude/skills/factory/SKILL.md:8-10`)

| Stage | Driven by | Entry | Exit condition | Source |
|---|---|---|---|---|
| Create job + worktree | orchestrator (skill text) | `/factory <feature>` or `/factory next` | job folder made, `job.json` written, `git worktree add` and repo setup succeed; "If any of it fails, stop and tell the user." | V1 `SKILL.md:103-117` **[V]** |
| Spec | subagent `spec-writer`, model opus | job created | "Wait for it to finish, then check that `spec.md` exists." | V1 `SKILL.md:118-120`; `.claude/agents/spec-writer.md:5` **[V]** |
| Build | subagent `builder`, model opus, spawned "with the name `builder-<job-id>`" | spec exists, or a review round asked for changes, or a human rework | first line of `build.md`: `STATUS: READY` goes to review, `STATUS: BLOCKED` goes to needs-human | V1 `SKILL.md:121-130`; `.claude/agents/builder.md:93-96` **[V]** |
| Review round N | four reviewer subagents | build READY | all four `review-*.md` files exist in `round-N/`; then all PASS goes to approve, any CHANGES goes back to build or to needs-human | V1 `SKILL.md:132-154` **[V]** |
| Approve | subagent `approver`, model opus | a round with all PASS | first line of `decision.md`: `APPROVE` goes to merge, `ESCALATE` goes to needs-human | V1 `SKILL.md:156-162`; `.claude/agents/approver.md` **[V]** |
| Merge | orchestrator, plain git | APPROVE, or human `/factory approve` | merged, or needs-human if the main checkout is not clean and on `main`, or the merge fails | V1 `SKILL.md:164-183` **[V]** |
| Needs human | orchestrator tells the human | any of the paths above | human runs `/factory approve` or `/factory rework` | V1 `SKILL.md:185-215` **[V]** |

Design rules that hold the loop together:

- **Files, not conversation, carry context.** "Agents get context from files, not the conversation, and write only their own file." (V1 `BUILD_PROMPT.md:86`; V1 `README.md:45-47`) **[V]**
- **One-line machine-readable headers.** Reviews start `VERDICT: PASS` or `VERDICT: CHANGES`; `build.md` starts `STATUS: READY` or `STATUS: BLOCKED`; `decision.md` starts `APPROVE` or `ESCALATE`. The orchestrator and the dashboard both key off that first line. (V1 `SKILL.md:127-130, 139-144, 159-162`) **[V]**
- **The spec is a test plan.** Each acceptance criterion is "one observable behaviour plus how to verify it"; the builder records evidence per criterion in `build.md`; the approver checks the list and must "Spot-check at least one criterion yourself." (V1 `spec-writer.md:42-46`; `builder.md:45-46`; `approver.md:33-34`) **[V]**
- **The same builder is resumed across rounds**, keeping its context: "resume the same builder with `SendMessage` to `builder-<job-id>`". A human rework instead spawns "a fresh `builder`". (V1 `SKILL.md:147-150, 212-214`) **[V]**
- **Nothing repo-specific lives in the factory files.** Every agent reads `AGENTS.md` or `CLAUDE.md` for setup, dev server and validation commands. (V1 `SKILL.md:37-38`) **[V]**
- **Commands are free-form prose handed to a skill**, not a parsed CLI. The author stresses this on camera: "this is not actually like a strict like schema or a strict spec". (VID ~14:10-14:40) **[V]**

**V2 changes to the loop** **[V]** (V2 `DESIGN.md:29-45`; V2 `.claude/skills/factory/SKILL.md:21-37`):

- Adds an **intake** agent at the front that returns ACCEPT (possibly rescoped), NEEDS-INFO or REJECT, and rates `RISK` (low/medium/high) and `SURFACES` (ui, security). (V2 `.claude/agents/intake.md:30-48`)
- Adds a deterministic **gate** between build and review: a script runs the repo's `factory/checks.sh` in the worktree; "No reviewer runs on a failing build." (V2 `SKILL.md:120-127`; V2 `factory/bin/gate`)
- Adds a deterministic **route** step that picks which reviewers run and on which model. (V2 `factory/bin/route:35-43`)
- Stage set becomes `intake`, `needs-info`, `spec`, `build`, `gate`, `review`, `approve`, `merging`, `needs-human`, `merged`, `rejected`, with legal moves in a `TRANSITIONS` table. (V2 `DESIGN.md:43-45`; V2 `factory/bin/job:41-51`)

## 2. State: where it lives, its format, and how work is claimed

### V1

- **Location.** Plain files under `factory/jobs/<job-id>/` in the user's **main checkout**, "never in a worktree". The folder is gitignored "runtime state that never lands in a commit". No database, no tracker. (V1 `SKILL.md:50-52, 58-60`; V1 `README.md:68`) **[V]** The author confirms on camera that the files are transient and would be lost on a re-clone. (VID ~15:00-16:00) **[V]**
- **Files per job.** `job.json`, `spec.md`, `build.md`, `rework-<k>.md`, `round-<N>/review-{security,ux,ui,code}.md`, `decision.md`. (V1 `SKILL.md:62-71`) **[V]**
- **`job.json` schema** (the whole of it) **[V]** (V1 `SKILL.md:75-89`):

  ```json
  { "id": "003-rate-limiting", "feature": "Rate limit the signup form",
    "branch": "factory/003-rate-limiting",
    "worktree": "/Users/you/code/my-app-factory/003-rate-limiting",
    "stage": "review", "round": 2,
    "reviews": { "security": "CHANGES", "ux": "PASS", "ui": "pending", "code": "PASS" } }
  ```

  `reviews` holds the current round only; earlier rounds are read from their `round-<N>/` folders. The file is rewritten whole on every change.
- **Who writes what.** The orchestrator session is "the only writer" of `job.json`. Each agent writes exactly one file. Both rules are instructions in prompts; nothing enforces them. (V1 `SKILL.md:8-11`; each agent file's first paragraph) **[V]** for the rule, **[I]** for "nothing enforces": V1 contains no scripts, hooks or settings file (repo tree listing).
- **Claiming a job id.** Atomic directory creation: "Claim it with `mkdir factory/jobs/<job-id>` (no `-p`). If that fails because another session took the number, pick the next number and try again." (V1 `SKILL.md:103-107`) **[V]**
- **Claiming a backlog item.** `factory/backlog.md` is a markdown checklist. The claim is an optimistic edit: "Claim it with one Edit that replaces its exact line with `- [x] <item> → claimed`. If the Edit fails because the line changed, another session claimed it: re-read the backlog and try the next `- [ ]` item." The job id replaces `claimed` afterwards. (V1 `SKILL.md:191-199`; V1 `factory/backlog.md`) **[V]**
- **Collision avoidance between sessions** rests on one-file-per-writer: "Each job has its own `job.json`, so sessions never write the same file." (V1 `SKILL.md:50-52`) **[V]** The original build prompt used one shared `factory/board.json`; the README says this was replaced by per-job files so several jobs can run at once. (V1 `BUILD_PROMPT.md:80-83`; V1 `README.md:110-112`) **[V]**
- **No leases, heartbeats or stale-claim recovery.** A session that dies leaves its job at whatever stage `job.json` last recorded, and V1 has no resume command. **[NF]** in V1.

### V2

- Same location and file-per-step idea, plus `issue.md`, `intake.md`, `round-<N>/checks.md`, `feedback-<k>.md`, `rejection.md`; worktrees move to `<repo>/.worktrees/<job-id>/`. (V2 `SKILL.md:45-61`) **[V]**
- **A script is the only writer of `job.json`** and "refuses illegal moves". The orchestrator is told "you never edit `job.json`". (V2 `factory/bin/job:1-8`; V2 `SKILL.md:10-13`) **[V]**
- **Transitions are checked against evidence on disk**, not against what the orchestrator says. Examples: build to gate requires `build.md` to start `STATUS: READY`, a clean worktree, at least one commit, the branch pushed, and exactly one open PR; gate to review requires `checks.md` to say PASS **for the current HEAD commit**; review to approve requires every routed reviewer's file to exist with a valid verdict and none CHANGES. (V2 `factory/bin/job:367-506`, especially `420-434`, `441-459`, `461-475`) **[V]**
- **Locking and atomic writes.** `load()` takes an exclusive `flock` on `jobs/<id>/.lock` held until the process exits; `save()` writes a temp file and renames it. (V2 `factory/bin/job:108-123`) **[V]**
- **`job.json` grows** to include `issue`, `pr`, `round_limit`, `intake {decision, rescoped, risk, surfaces}`, `agents.reviewers`, `gate`, `cost_usd`, `started`, `ended`. (V2 `factory/bin/job:534-542`; V2 `examples/jobs/002-show-a-history-of/job.json`) **[V]**
- **The queue is GitHub issues** labelled `factory`. Claiming is `job create <issue>`, which refuses if the issue already has a job, is closed, lacks the label, or no concurrency slot is free. (V2 `factory/bin/job:517-545`) **[V]**
- **Resume is first-class**: "State lives in files, so a new session picks up where a dead one stopped", with a per-stage recipe (for review, "spawns only the reviewers whose `review-<r>.md` is missing in the current round"). (V2 `SKILL.md:176-183`) **[V]**

## 3. Parallel reviews

- **How they are launched.** As Claude Code **subagents of the orchestrator session**, not separate sessions: "Spawn all four reviewers **in one message**, so they run in parallel." Each is a file in `.claude/agents/` with its own `tools` and `model` frontmatter, selected by `subagent_type`. (V1 `SKILL.md:23-31, 136-138`) **[V]** The video shows them as background agents the author can open individually. (VID ~12:10-12:50) **[V]**
- **Prompt each gets.** One line of absolute paths and the round number: `Job folder: … Worktree: … Branch: factory/<job-id>. Review round N.` plus a port for ux and ui. (V1 `SKILL.md:93-99, 136-138`) **[V]**
- **Reviewers and focus (V1).** All have tools `Read, Grep, Glob, Bash, Write`, read `AGENTS.md`, `spec.md`, `build.md` and `git diff main...<branch>`, and from round 2 re-read their own previous review to "Check whether each finding was fixed." **[V]**

  | Reviewer | Model | Focus | Blocks (CHANGES) only for | Source |
  |---|---|---|---|---|
  | `reviewer-security` | opus | access control, input handling, XSS, data exposure, payments and identity, abuse/rate limits, secrets in commits, new dependencies | "real, blocking security problems in this branch's change"; pre-existing issues go under Notes | V1 `.claude/agents/reviewer-security.md:5, 33-46, 60-63` |
  | `reviewer-code` | sonnet | correctness, simplicity, reuse, conventions, docs, commits; also **re-runs the repo's validation commands** | "A failing check is always CHANGES. Otherwise use CHANGES only for bugs, spec gaps or clear convention breaks." | V1 `.claude/agents/reviewer-code.md:5, 32-48, 66-67` |
  | `reviewer-ux` | sonnet | flows, loading/empty/error states, user kinds, copy, accessibility, mobile; starts the dev server and drives a browser with the `agent-browser` CLI | "problems a visitor would actually hit that are in scope for the spec"; PASS if nothing user-facing | V1 `.claude/agents/reviewer-ux.md:5, 31-51, 66-67` |
  | `reviewer-ui` | sonnet | visual consistency with theme/tokens, one-off CSS, alignment, overflow, contrast; screenshots at desktop and phone widths | "visible inconsistencies or breakage"; taste goes under Notes; PASS if nothing visual | V1 `.claude/agents/reviewer-ui.md:5, 34-53, 68-69` |

- **Review file format.** `VERDICT: PASS | CHANGES`, then `## Findings` (numbered, `path:line`, problem, wanted fix; "None." when empty), then optional `## Notes` for non-blocking remarks. (V1 `reviewer-security.md:50-64`) **[V]**
- **How findings are merged.** They are not merged, deduplicated or ranked. **[V]** The combination rule is a conjunction of first lines: all PASS advances, any CHANGES loops. The orchestrator reads only the verdict line. The **builder** is the one that reads the full files: "Address each finding in a `VERDICT: CHANGES` file. Notes in `VERDICT: PASS` files are optional", and must log "each review finding and what you did about it, or why you didn't change anything". The **approver** reads every round's reviews and may escalate if a Note "describes a real problem". (V1 `SKILL.md:139-154`; V1 `builder.md:27-29, 87-90`; V1 `approver.md:35-36`) **[V]**
- **Barrier semantics.** "WAIT FOR ALL … Never resume the builder mid-round." A reviewer that finishes without its file, or with an invalid first line, stops the job: "stop and tell the user." (V1 `SKILL.md:139-144`) **[V]**
- **Rounds allowed.** "`MAX_RESUMES = 2`: after round 1 the builder can be resumed at most twice, so a run has at most 3 review rounds." A human rework "gets a fresh `MAX_RESUMES`". (V1 `SKILL.md:33-35, 214`) **[V]** When rounds run out the orchestrator itself writes `decision.md` as `ESCALATE` with "Review rounds exhausted. Outstanding CHANGES in round-<N>/ from: <reviewers>." (V1 `SKILL.md:151-154`) **[V]**
- **Observed in the shipped examples:** in three of the four UX/UI example reviews the reviewer says it did not open a browser ("Diff review only; I did not run the browser"), despite the instruction to look at the page. (V1 `factory/jobs/001-blog-reading-time/round-1/review-ux.md:7`; `factory/jobs/002-not-found-page/round-1/review-ui.md`, `review-ux.md`) **[V]** That prompt-only review steps get skipped is my reading, not the author's. **[I]**

**V2 changes** **[V]**:

- **Not every job gets every reviewer.** A script maps intake's risk and surfaces to reviewers and models: low risk gets a Haiku code review only; medium/high get Sonnet; a `ui` surface adds ux (Sonnet) and ui (Haiku); a `security` surface adds security (Opus). (V2 `factory/config.json:11-19`; V2 `DESIGN.md:68-83`)
- **Reviewers no longer run tests.** "`factory/checks.sh` already passed on this commit … Don't re-run the test suite, lint or build." (V2 `.claude/agents/reviewer-code.md:32-37`)
- The code reviewer gains a **tests** lens: "no existing test was weakened, skipped or special-cased to pass". (V2 `reviewer-code.md:51-52`)
- Every step file opens with a `## Summary` of 3 to 5 bullets "a human can skim on the dashboard". (V2 `DESIGN.md:13-15`)
- Limit becomes `max_rounds: 3` **build** rounds, enforced by the script; a gate failure uses up a round; human feedback resets the budget (`round_limit = round + max_rounds`). (V2 `config.json:3`; V2 `factory/bin/job:452-459, 468-475, 486`)

## 4. The human-review decision

### The rubric (V1 `.claude/agents/approver.md:29-47`) **[V]**

> APPROVE only if all of these hold:
> - Every acceptance criterion in the spec is met, with evidence in build.md that you find convincing. Spot-check at least one criterion yourself.
> - All four reviews in the final round are `VERDICT: PASS`, and no Note in them describes a real problem.
> - `git merge-tree --write-tree main <branch>` reports no conflicts.
>
> ESCALATE if any of them fails, or if the change:
> - touches money, access or identity: payments, auth, permissions, or database and storage security rules;
> - changes deploy, CI or hosting config, or the build scripts it runs;
> - migrates a database schema, sends email, writes production data, or adds a dependency;
> - rests on a spec Assumption that is really a product or business decision, such as pricing, public copy about the business, or what is free versus paid.

So the decision is made by one Opus subagent applying a prose checklist: three quality conditions plus four categories of change that always go to a human regardless of quality. The stakes are stated to the agent: "APPROVE means the orchestrator merges the branch into `main` with no human looking, so approve only what you would merge yourself." (V1 `approver.md:10-12`) **[V]** The escalation list is meant to be tailored per repo. (V1 `README.md:78-80`; VID ~07:35-07:55, where billing and course access are added for the author's site) **[V]**

The spec feeds the rubric: the spec writer must list `## Assumptions`, and "The approver escalates to a human when one of these is a product decision." (V1 `spec-writer.md:51-53`) **[V]**

### All the ways a job reaches needs-human, and what reason is recorded

| Path | Reason recorded where | Source |
|---|---|---|
| Approver escalates | `decision.md`: first line `ESCALATE`, `## Why` (two or three sentences), `## Acceptance criteria` (each one met / not met and how the approver knows), `## For the human` ("the exact decision or check you need from them, and the files to look at") | V1 `approver.md:49-65` **[V]** |
| Review rounds exhausted | `decision.md` written by the orchestrator: `ESCALATE` plus one sentence naming the reviewers still asking for changes | V1 `SKILL.md:151-154` **[V]** |
| Builder blocked | `build.md`: first line `STATUS: BLOCKED`, explanation under `## Blocked` | V1 `builder.md:93-96` **[V]** |
| Approved, but the main checkout is dirty or not on `main`; or the merge fails | **Only in the chat**: "tell the user the job is approved but the main checkout is busy". No file is written, and `decision.md` still says `APPROVE`. | V1 `SKILL.md:170-172, 180-181` **[V]** |

The last row is a real gap, and it shows on camera: a job sits in "Needs human" while its decision file reads APPROVE with nothing for the human, and the author has to ask the session why. "We seem to have approved this but there says there's nothing for the human but it still needs a human call." (VID ~21:50-22:20) **[V]** V2 closes it: every script-made escalation writes `decision.md` through one `escalate()` helper. (V2 `factory/bin/job:339-341, 436-439, 455-457, 471-473, 606-626`) **[V]**

A worked example of a recorded reason: the reading-time job passed all four reviews, and the approver escalated solely because the branch touched a prerender script, with a `## For the human` section that states the one decision needed, its consequence, and the files to open. (V1 `factory/jobs/001-blog-reading-time/decision.md:4, 20-25`) **[V]**

### Where the human sees it (V1) **[V]**

1. In the orchestrator session: "Tell the user which job is waiting, give the worktree path, and quote `decision.md` (or the BLOCKED reason from `build.md`)." (V1 `SKILL.md:185-189`)
2. On the dashboard: the card moves to a "Needs human" column, gets a "your call" flag and a hint showing the two commands to type; clicking it opens the job's files, with `decision.md` rendered under a coloured ESCALATE banner. (V1 `factory/dashboard.html:339-358, 439-444`; VID ~13:00-13:30)

### V2 changes **[V]**

- Rubric swaps the merge-conflict check for "The change stays inside intake's Scope" and adds: "Don't escalate to be safe: the human should get a real decision to make, not a second review of a change that is fine." (V2 `.claude/agents/approver.md:13-17, 37-53`)
- The reason is also posted **on the PR** as a comment headed "Factory: needs a human", the PR is marked ready, and the issue is labelled `factory:needs-human`. (V2 `factory/bin/job:490-498`)
- A risk rating now exists (intake's low/medium/high), but it only selects reviewers. It is **not** an input to the approve-or-escalate decision except through the approver reading `intake.md`. (V2 `factory/bin/route`; V2 `approver.md:27-33`) **[V]** for what the files say; that risk does not directly gate human review is **[I]** from the absence of any such rule.

## 5. The inspection interface

- **What it is.** One self-contained static HTML file, `factory/dashboard.html`, about 600 lines with inline CSS and JS and no dependencies. Served by `cd factory && python3 -m http.server`, opened at `http://localhost:8000/dashboard.html`. (V1 `README.md:84-91`; V1 `BUILD_PROMPT.md:102-106`) **[V]**
- **How it gets data.** It has no backend. Every 2 seconds it fetches the `jobs/` **directory listing** that Python's http.server generates, parses the links to find job folders, fetches each `jobs/<id>/job.json`, and for earlier rounds fetches each `round-<n>/review-<lens>.md` and reads the first line. The drawer lists a job's `.md` files the same way. (V1 `factory/dashboard.html:267, 304-327, 400-408, 413-422`) **[V]**
- **Board view.** Six columns: Spec, Build, Review, Approve, Merged, Needs human, each with the agent and model under the heading and a count. (V1 `dashboard.html:268-275`) **[V]**
- **Per-job card.** Job number and slug, the feature text, the branch name, a pulsing dot while live, and one row of four chips (sec, ux, ui, code) **per review round** that fill in green or amber as verdicts land. Needs-human cards get a "your call" flag and the approve/rework commands. (V1 `dashboard.html:329-358`) **[V]** The author calls the chips filling in his favourite part. (VID ~20:40-20:55) **[V]**
- **Per-job drawer.** Click a card: header with id, stage and round; a file list ordered spec, build, decision, rework notes, then reviews grouped by round, each with a coloured dot from its first line; the selected file rendered by a small built-in markdown renderer with the verdict line shown as a banner. (V1 `dashboard.html:424-486, 531-594`) **[V]**
- **It is read-only.** No buttons act on jobs; the footer and the hints only display the slash commands to type into Claude Code. (V1 `dashboard.html:243-248, 356`) **[V]**
- **Robustness touches.** Unknown stages raise a banner; a missing or malformed review shows as `sec?`; fetch errors turn the status line red. (V1 `dashboard.html:329-337, 361-383, 385-398`) **[V]**

**V2 additions** **[V]** (V2 `factory/dashboard.html:287-295, 350-405, 433`; V2 `README.md:113-127`): seven columns (Intake, Spec, Build, Review, Approve, Needs human, Done); a gate chip before the review chips; links to the issue and PR; risk level, API-equivalent cost and elapsed time per card; a totals line ("N running · $X"); needs-human shown in red; the hint becomes "merge PR #n to approve, or give feedback". Cost is computed by the `job` script from Claude Code's subagent transcript files under `~/.claude/projects/`, which the author notes "isn't a documented interface". (V2 `factory/bin/job:249-299`; V2 `DESIGN.md:117-125`)

## 6. Worktrees and concurrency

### V1 **[V]**

- **One worktree and one branch per job**, created from local `main`: `git worktree add -b factory/<job-id> <worktree> main`, at `../<repo>-factory/<job-id>/`, a sibling of the repo. (V1 `SKILL.md:108-114`)
- **One orchestrator session per job.** "To run three features, open three sessions in this repo and start `/factory` in each. Your session orchestrates only the job it started or was handed." The demo runs three in tmux panes. (V1 `SKILL.md:42-45`; VID ~17:20-18:30)
- **No central coordinator.** Sessions coordinate only through the filesystem claims in section 2. There is no concurrency limit. **[V]** for the mechanism; "no limit" is **[NF]**.
- **Division of labour.** The orchestrator session "stays in the main checkout", owns `job.json`, spawns agents, and performs the merge. Agents work in the worktree. "The main checkout is the user's, and it may be dirty or on another branch. Only **Merge** touches it." (V1 `SKILL.md:47-52`)
- **Agents must be told where to work every time.** Subagent shells start in the main checkout, so each agent file says "start every Bash command with `cd <worktree> && `, and give Read, Grep and Glob absolute paths under the worktree". The builder checks `git branch --show-current` first and writes BLOCKED if it is wrong. (V1 `builder.md:14-20, 35-36`)
- **Port and browser isolation by convention.** Builder gets port `5100 + 10n`, ux `5101 + 10n`, ui `5102 + 10n` for job number `n`; each passes `--session <job-id>-<role>` to `agent-browser`. (V1 `SKILL.md:97-99`; V1 `builder.md:52-58`)
- **Worktrees were bolted on.** They were added on camera in a second prompt after the first single-job run. (VID ~16:16-16:40) The main checkout remained a shared choke point for merges, which is the source of the failures in section 9.

### V2 **[V]**

- **One orchestrator session for all jobs**, running up to `concurrency` (default 3) at once, spawning every agent "in the background". "There are no per-job orchestrators to coordinate." (V2 `DESIGN.md:55-60`; V2 `SKILL.md:8-10, 69-74`)
- **The concurrency limit is enforced by the script**, not the prompt: `job create` and the `needs-info → intake` move call `require_slot`, and `job queue` emits `hold` rows when slots are full. (V2 `factory/bin/job:132-140, 517-524, 582-590`)
- **Context discipline for the long-lived orchestrator.** Agents "reply with one line"; the orchestrator reads files "only by their first line (`head -1`)… Your context has to last the whole run." (V2 `SKILL.md:63-65`)
- Worktrees move inside the repo to `.worktrees/<job-id>` (gitignored) and are cut from `origin/<base>` after a fetch. (V2 `factory/bin/job:404-406, 538`; V2 `INSTALL.md:119-131`)

## 7. Merge behaviour

- **V1: local auto-merge, no PR, no push.** On APPROVE the orchestrator runs, in the user's main checkout, `git merge --no-ff factory/<job-id> -m "Merge factory/<job-id>"`, then removes the worktree and deletes the branch, and sets `stage: "merged"`. "Never push." Preconditions: `git status --porcelain -- . ':!factory/backlog.md'` prints nothing and the current branch is `main`. On failure: `git merge --abort`, needs-human. (V1 `SKILL.md:164-183`) **[V]**
- **V1 human approval is the same merge**, triggered by `/factory approve <job-id>`. (V1 `SKILL.md:201-203`) **[V]** On camera the author also just says "merge it in now" in free text. (VID ~23:00) **[V]**
- **V2: PR-based auto-merge.** The builder pushes the branch and opens a **draft** PR "Closes #n" in round 1, and is told "Never mark the PR ready and never merge it." (V2 `.claude/agents/builder.md:89-94`) On APPROVE the `job merge` script fetches and merges `origin/<base>` into the branch, runs the gate again, pushes, marks the PR ready, runs `gh pr merge`, and deletes the remote branch; any failure escalates. (V2 `factory/bin/job:595-630`) **[V]**
- **V2 human approval is merging the PR on GitHub.** "You approve by merging." The script notices on its next `queue` run and moves the job to `merged`, at any stage. (V2 `DESIGN.md:105-111`; V2 `factory/bin/job:551-555`) **[V]**
- **Neither version deploys.** (V2 `README.md:153-154`; V1 has no deploy step) **[V]**

## 8. Trust assumptions

Every item below assumes the agent is trusted and runs unsandboxed on the user's machine.

**V1**

1. **Permission prompts are bypassed in the demo.** "I've got bypass permissions on, so this is going to let Claude do whatever it wants, but you can set this to your level of comfort." (VID ~04:10-04:25) **[V]** The repo sets no permission mode; the factory spawns many Bash-using subagents and would stall on prompts otherwise. **[I]**
2. **Every agent has unrestricted `Bash`** on the host (`tools: Read, Grep, Glob, Bash, Write`, plus `Edit` for the builder). "You never edit code or any other file" is an instruction, not a restriction: Bash can write anywhere the user can. (V1 agent frontmatter, e.g. `reviewer-security.md:4`) **[V]** for the tool lists, **[I]** for the consequence.
3. **Shared state is directly writable by every agent.** Job folders sit in the main checkout and each agent writes its file there by absolute path. Any agent could rewrite another's review, the `decision.md` that triggers a merge, or `job.json`. (V1 `SKILL.md:50-52`; V1 `builder.md:17-20`) **[V]** for the layout, **[I]** for the consequence.
4. **Verdicts are self-reported first lines of files.** The orchestrator advances on `VERDICT: PASS`, `STATUS: READY` and `APPROVE` with no check of who wrote the file or whether the evidence is real. (V1 `SKILL.md:127-130, 139-144, 159-162`) **[V]**
5. **The orchestrator has merge rights on the user's `main`** and exercises them without a human when a subagent writes `APPROVE`. (V1 `SKILL.md:164-178`; V1 `approver.md:10-12`) **[V]**
6. **Agents share one git object store with the user's repo** through worktrees, and receive absolute host paths in prompts. (V1 `SKILL.md:93-95, 111-114`) **[V]**
7. **Agents run the project's code on the host**: dependency installs, tests, builds, and dev servers on host ports. The UX reviewer is warned "Don't sign in or submit forms: the dev server may talk to real services", so real service credentials may be in reach. (V1 `SKILL.md:115-117`; V1 `reviewer-ux.md:31-38`) **[V]**
8. **Agents take instructions from the repo they are reviewing.** All read `AGENTS.md`/`CLAUDE.md`; reviewers read it wherever they find it, and the branch under review can change it. (V1 `SKILL.md:37-38`) **[V]** for the reading, **[I]** for the risk.
9. **The orchestrator's model can address any subagent** (`SendMessage` by name) and is trusted to keep its own state file honest. (V1 `SKILL.md:147-150`) **[V]**
10. **A host-installed browser automation CLI** (`agent-browser`) is driven by three of the agents. (V1 `README.md:73-75`) **[V]**
11. **The dashboard serves the whole `factory/` directory over unauthenticated HTTP** via `python3 -m http.server`, which binds all interfaces by default. (V1 `README.md:84-88`) **[V]** for the command, **[I]** for the bind address (Python default, not stated in the repo).

**V2 adds some guardrails and some new trust**

- Guardrails **[V]**: state transitions verified by script (section 2); the gate "runs the main checkout's copy of `checks.sh`, so a branch can't edit the checks it is judged by" and fails a branch that modifies `protected_paths` (V2 `factory/bin/gate:9-12, 41-52`); issue text is written to `issue.md` as quoted data with an explicit "not instructions" preamble, with comments only from the issue's author and the operator (V2 `factory/bin/job:193-218`); intake, the first reader of untrusted text, has no shell (V2 `intake.md:4`); the label is "the trust boundary" (V2 `DESIGN.md:129-136`).
- New trust **[V]**: needs "an authenticated `gh` that can push to the repo" and manage labels (V2 `README.md:24-25`; V2 `INSTALL.md:14-15`); the builder itself runs `git push` and `gh pr create` (V2 `builder.md:89-94`); a script running as the user runs `gh pr merge` with no human (V2 `factory/bin/job:620-624`); the gate executes the branch's tests and build on the host as the user, with that `gh` login in reach (V2 `factory/bin/gate:55-58`); a `Stop` hook on the builder runs a repo script on the host (V2 `builder.md:6-10`); the cost feature reads Claude Code's private transcript files in the user's home directory (V2 `factory/bin/job:249-252`).
- Still prompt-only in V2 **[I]**: "Push only the job branch", "write exactly one file", and "never merge" for agents. Any agent with Bash and the user's `gh` login could do otherwise; the scripts constrain the *orchestrator's* state changes, not what agents can touch.

## 9. Weaknesses and lessons the author flags

From the video **[V]**:

- **The dirty main checkout kept blocking things.** The first run refused to start because the factory's own files were uncommitted (~10:45). Approved jobs later fell into needs-human because `/factory next` had edited `backlog.md` in the main checkout (~21:50-22:40; fix: exempt that file, now at V1 `SKILL.md:167-170`), and then again because of the fix itself being uncommitted (~23:35).
- **The approver escalates too readily.** "I have a feeling we're going to need to lax the guard rails. I think like all of these things Claude is going to figure out some reason to get me to look at them." (~21:20-21:35)
- **Cost.** "It's going to cost more money. There's no way around it." Subagents pass context back and forth. (~26:10-26:50)
- **State is transient.** Job files are gitignored and vanish on re-clone; he would back them up to cloud storage. (~15:00-16:00)
- **Parallelism needs worktrees**, added after the first run. (~16:16)
- **Orchestrator model choice.** Subagents are the speed limit, not the orchestrator; his intuition is the orchestrator should be the smart model. (~18:30-19:15)
- **Next steps he names:** GitHub issues as intake, production error feeds (Sentry), infrastructure metrics, post-deploy watching. (~24:00-25:45)
- **Build your own, small.** "You're not relying on like some dude's factory skill … you know exactly how it works." (~19:35-20:10)

From V2's "What changed from v1" table (V2 `DESIGN.md:139-151`) **[V]**:

| V1 weakness | V2 answer |
|---|---|
| One job per session, one `/factory <feature>` at a time | One orchestrator drains a queue, `concurrency` jobs at once |
| "Every job gets all four reviewers" | Intake rates risk and surfaces; a script routes reviewers and models |
| "Every verdict is an LLM opinion" | `checks.sh` gates before review and before merge |
| "Local `git merge`, needs a clean main checkout" (attributed to "v1 on-camera merge failures") | A PR per issue, merged with `gh pr merge` |
| `/factory approve` | Merge the PR on GitHub |
| "The spec writer can stall on questions" | Intake asks on the issue and parks the job |
| "Cost invisible" ("the most common comment") | Cost and time per job on the dashboard |

From V2's commit history after release (titles only; the commits have no bodies) **[V]** for the titles, **[I]** for reading them as lessons:

- "Enforce the factory concurrency limit in the job script" (`3ce1b9c`): the limit moved from prompt to script.
- "Stop protecting project tests from factory jobs" (`629500c`): protecting test files deadlocked jobs. The shipped example shows it: the spec required editing a protected test file, the builder worked around it, the reviewer objected, and the job burned three rounds before a human was asked. (V2 `examples/jobs/003-add-multiply-divide-power/decision.md`; V2 `INSTALL.md:73-78`)
- "Keep the code reviewer off commit trailers and process nitpicks" (`fb40265`): a reviewer was blocking on non-code matters.
- "Keep factory agents to their own dev server and the lines they change" (`34dbcce`): the added text is "never kill by process name" and "Never reformat a whole file", so presumably parallel jobs had been stopping each other's dev servers and agents had been reformatting whole files. (V2 `.claude/agents/builder.md:52-54, 80-81`)
- "Always run the factory builder on Opus" (`57ea08a`): routing the builder to cheaper models was withdrawn.
- "Keep factory worktrees inside the repository" (`a3dee47`), "Move a factory job to merged when its PR is merged by hand at any stage" (`0e29a15`), "Let the factory reject a job that waits on a human" (`b50b153`), "Replace /factory rework with free-text /factory" (`60a63a8`), "Open every factory step file with a short summary" (`f880733`).

## What carries over to a sandboxed, server-backed version

Using our glossary terms.

1. **The stage sequence**: spec, build, parallel reviews, bounded fix rounds, then a closing judgement. It maps onto one Worker carrying one Task to a Verdict.
2. **The spec as a checkable contract**: acceptance criteria that each say how to verify them, evidence recorded per criterion at build time, re-checked at the end.
3. **One-line machine-readable outcomes plus prose detail** (`VERDICT:`, `STATUS:`, `APPROVE|ESCALATE`). These become typed fields the Worker submits to the Coordinator, with the prose as attached artifacts.
4. **The approver rubric, repurposed as the Verdict rubric.** Its two halves fit our two Verdicts directly: "all quality conditions hold and nothing sensitive is touched" becomes *open a PR*; "any condition fails, or the change is in an always-escalate category" becomes *ask the Operator to review first*. The four categories (money/access/identity; deploy/CI/hosting; schema, email, production data, new dependency; product decisions hiding in spec assumptions) are a good default list, and per-repo tailoring is expected.
5. **The reason record**: `Why`, per-criterion met/not met with how it was checked, and `For the human` naming the exact decision and the files to open. This is the part the Operator liked, and it is a small fixed structure.
6. **Every route to "needs the Operator" must write a reason.** V1's missing reason on the merge-blocked path confused the author on camera; V2 fixed it with a single escalate helper. Rounds exhausted and builder blocked each have their own reason shape.
7. **Reviewer lenses and their blocking rules**: security, code, UX, UI, each told to block only on real problems introduced by this change and to put taste and pre-existing issues under Notes. Run as subagents inside the Worker's own Claude Code session, in one message, with a wait-for-all barrier.
8. **Bounded rounds with a defined exhaustion outcome** (three rounds, then to the Operator with the outstanding reviewers named), and a fresh budget after Operator feedback.
9. **Resume the same builder context across rounds**, and re-read your own previous review to check fixes.
10. **V2's deterministic spine**: a single writer of state that holds the legal-transition table and refuses moves the evidence does not support. That is our Coordinator's job description. V2's checks ("the gate result must be for the current HEAD commit", "every routed reviewer has reported") are concrete examples of what the Coordinator can verify.
11. **A deterministic gate before any reviewer runs** (the repo's own checks), so review rounds are not spent on a failing build.
12. **Risk-based reviewer routing** as an option: not every Task needs four reviewers.
13. **The board's content**: columns by stage, a row of review chips per round, a distinct needs-Operator column, and a click-through to each step's document with its verdict as a banner. The 3-to-5-bullet summary at the top of every step file is cheap and makes the board skimmable.
14. **Stating the stakes to the judging agent**, and V2's counterweight: "Don't escalate to be safe: the human should get a real decision to make."
15. **Operator feedback as a first-class input** that outranks the spec and reviews and restarts the loop (`rework-k.md` / `feedback-k.md`).

## What does not carry over, and why

1. **Auto-merge on APPROVE (both versions).** We never auto-merge. Consequence: the approver's question changes from "would you merge this yourself?" to "can a PR be opened without the Operator looking first?", which is a lower-stakes call and may warrant a less conservative rubric.
2. **State as files in the main checkout, written directly by agents.** Our Workers are untrusted and cannot see the host filesystem. State goes to the Coordinator through scoped tokens; a Worker can only write its own Task's records.
3. **Filesystem claims** (`mkdir` without `-p`, optimistic line edits in `backlog.md`, `flock`). They assume a shared disk and honest participants. Claims become Coordinator operations. Note the original has no leases or stale-claim recovery to copy.
4. **Git worktrees of the user's repo as the isolation unit.** They share the object store and sit on the host. A Sandbox replaces the worktree; how the repo gets in and the branch gets out is a separate question (tickets 01 and 09).
5. **The orchestrator as an LLM session that holds the state machine** (V1 entirely, V2 partly). The Operator wants orchestration deterministic. In our design the loop skill runs *inside* the Worker and reports to the Coordinator; no trusted LLM session sits in the middle spawning agents across jobs.
6. **One orchestrator spawning every job's agents as its own subagents (V2), or one terminal session per job in the main checkout (V1).** Our Workers are separate processes in separate Sandboxes that pull work.
7. **Trusting self-reported verdicts.** In the original, the reviewers, the builder and the approver are separate subagents but share one trust domain and one filesystem. In ours the whole loop, reviewers included, runs inside one untrusted Worker, so "four reviews passed" is the Worker's claim about itself. The Coordinator can check structure (all reviews present, round count, commit ids match) but not honesty. The Verdict is advice to the Operator, never an authorisation.
8. **The "only writer" and "write exactly one file" rules as prompt text.** They must be enforced by the Coordinator's API and token scopes instead.
9. **The gate running on the host with the user's credentials** (V2). Running a branch's tests is running untrusted code. It must happen inside the Sandbox, which means the result is again self-reported unless the Coordinator or host re-runs it somewhere isolated.
10. **The dashboard's data path**: a static page scraping Python's directory listing. Ours reads from the Coordinator. The layout carries over; the plumbing does not.
11. **Bypass-permissions on the host.** Acceptable in ours only because the Sandbox is the boundary; it is a property of the Sandbox, not of the host session.
12. **Per-job port arithmetic and `agent-browser --session` names** to keep parallel jobs from colliding on one machine. Each Sandbox has its own network namespace, so the convention is unnecessary (assuming sbx isolates ports; see ticket 01).
13. **Cost from `~/.claude/projects` transcripts** (V2). Host-side, undocumented format, and the transcripts would live inside the Sandbox.
14. **GitHub issues and labels as queue and trust boundary** (V2). Our queue is the Coordinator; external Tickets are at most references (ticket 13).
15. **`/factory approve` and `/factory rework` as free-form text to a skill.** The Operator's decisions should be explicit Coordinator operations through the host CLI.
16. **Agents reading `AGENTS.md` from the branch under review as trusted instructions.** Harmless when the Worker is already untrusted, but it means nothing a Worker reports can be assumed to have followed the host's rules.

## Open questions research could not settle

1. **How often the approver escalates in practice.** The author's impression is "too often", and V2 added "Don't escalate to be safe", but there are no numbers in either source. In the demo the approver escalated two of the four jobs shown (the paywall change and the reading-time change); the other two were approved and then blocked by the dirty checkout, so none of the four merged without the author stepping in. (VID ~13:00, ~21:10-23:50; that the copy-button job had been approved is inferred from it failing at the merge step.)
2. **Whether the reviewers actually exercise the UI.** Three of four shipped UX/UI example reviews say they did not open a browser. Whether that is typical is unknown, and nothing in either version checks it.
3. **Whether the example jobs in V1 are from the video's run.** The README says `002-not-found-page` was merged by the approver "on its own" (V1 `README.md:102-103`), while in the video the 404 job was approved, then blocked by a dirty checkout, and merged by hand. The job numbering also differs from the video's. Could not be reconciled from the sources.
4. **What permission mode the author intends for real use.** The video uses bypass permissions and says "set this to your level of comfort"; neither README says what is required for the factory to run unattended.
5. **How the factory behaves when a subagent crashes or the orchestrator's context compacts in V1.** V1 has no resume path; V2 added one. Not exercised in any source.
6. **How the PDF guide ("A Developer's Guide to Software Factories") describes the design.** It is behind a newsletter signup and was not fetched.
7. **Race safety of V2's `job create` with zero existing jobs.** With no job folders there is no lock to contend on, so two concurrent creates could both pass the slot check. Read from the code, not tested; and V2 assumes a single orchestrator, so it may never arise.
8. **Whether Claude Code subagents run inside an sbx Sandbox behave the same** (parallel launch in one message, `SendMessage` resume of a named subagent, per-agent `model` frontmatter). This is a question for ticket 01, not answerable from these sources.
