# The software-factory skill

Type: research
Status: resolved

## Question

How does the software-factory loop that inspired this project actually work?

Sources: https://www.youtube.com/watch?v=ctoaIC4LHmI and https://github.com/zazencodes/zazencodes-season-3/tree/main/src/software-factory-claude-code

- The stages of the loop and what moves work from one to the next.
- Where its state lives and how work is claimed.
- How the parallel reviews are run, which reviewers exist, and how their findings are combined.
- What decides between human review and no review, and what reasons are recorded.
- What the inspection interface shows.
- How it uses worktrees, and what its coordinator does.
- Which parts assume a trusted, unsandboxed agent and so will not carry over as they are.

## Answer

Full findings, with a citation for every claim: [../research/software-factory-skill.md](../research/software-factory-skill.md). Repo read at commit `13f309a`; the video's description and auto-generated transcript were both retrieved.

There are two versions. The ticketed directory and the video are v1 (one skill, seven subagents, markdown files, no scripts). A sibling directory, `software-factory-claude-code-v2`, is the author's rewrite and moves state changes into deterministic scripts.

- **Stages.** spec-writer, then builder, then four reviewers in parallel, then an approver. Each agent writes one file whose first line is machine-readable (`STATUS: READY|BLOCKED`, `VERDICT: PASS|CHANGES`, `APPROVE|ESCALATE`); the orchestrating session reads only that line to pick the next stage. v2 adds an intake agent in front and a scripted checks gate before review.
- **State and claiming.** Files in `factory/jobs/<job-id>/` in the user's main checkout, gitignored: a small `job.json` plus one markdown file per step. A job id is claimed by `mkdir` without `-p`; a backlog line by an edit that fails if the line changed. No leases or stale-claim recovery. In v1 "only the orchestrator writes `job.json`" is prompt text; in v2 a script is the only writer, holds a transition table, and refuses moves the files do not support.
- **Parallel reviews.** Subagents of one Claude Code session, spawned in a single message, with a wait-for-all barrier. Lenses: security (Opus), code, UX, UI (Sonnet). Findings are not merged: all PASS advances, any CHANGES resumes the same builder, which reads every review file. At most three review rounds, then the job goes to the human. v2 routes reviewers by risk, so a low-risk change gets one.
- **Human review or not.** One approver agent applies a prose rubric. It approves only if every acceptance criterion has convincing evidence, all reviews pass with no real problem in their notes, and the branch merges cleanly. It always escalates changes touching money, access or identity; deploy, CI or hosting; schema, email, production data or new dependencies; or a product decision hiding in a spec assumption. The reason is `decision.md`: Why, each criterion met or not and how it was checked, and "For the human" naming the exact decision and files.
- **Interface.** A static HTML page served by `python3 -m http.server`, polling every two seconds and scraping the directory listing. Columns by stage, a row of reviewer chips per round, a "Needs human" column, and a click-through drawer showing each step's file with its verdict as a banner. Read-only.
- **Worktrees and coordination.** One worktree and branch per job. In v1 each job has its own orchestrator session and nothing coordinates them but the filesystem. In v2 one session runs every job and a script enforces the concurrency limit.
- **Merge.** Both versions merge with no human when the approver says APPROVE: v1 with a local `git merge` into `main`, v2 with `gh pr merge`. Our never-auto-merge rule departs from both.
- **Trust assumptions that will not carry over.** Agents have unrestricted Bash on the host (the demo runs with permissions bypassed), write shared state directly, share the user's git object store, run project code and dev servers on the host, and self-report verdicts that trigger a merge. In our design all four reviews run inside one untrusted Worker, so a Verdict is advice the Coordinator can check for shape but not for honesty.
- **Lessons the author flags.** The dirty main checkout repeatedly blocked merges; the approver escalates too readily; one escalation path recorded no reason and confused him on camera; cost; all-LLM verdicts needed a deterministic gate.
