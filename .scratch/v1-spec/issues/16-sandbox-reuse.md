# Sandbox reuse

Type: grilling
Status: resolved
Blocked by: 07, 09

## Question

What does a Sandbox carry from one Task to the next, and when must it be thrown away?

[The Task model](06-task-model.md) has a Worker take Task after Task: it holds one at a time and asks for the next when its Task completes. So reuse is the default, and what is left to decide is:

- What is reset between Tasks: the clone (branches, uncommitted files, the checked-out ref), build output, and the Claude session's context.
- How a Worker starting a Task gets to the right starting point: the Repository's main line, or a dependency's unmerged branch from `origin`.
- Whether anything forces a fresh Sandbox (a released claim, a rejected change, a Task for a different Repository).
- What the Operator does with a Sandbox whose Worker has no claimable Task.

Facts that bear on this:

- A Sandbox's Repository is fixed at creation and cannot be changed ([sbx mechanics](01-sbx-mechanics.md)).
- A Sandbox stops about 30 seconds after its last command, restarts in about 2 seconds, and keeps its clone across the restart ([sbx trial](15-sbx-trial.md)).

Facts from [Factory loop](07-factory-loop.md) that bear on this:

- `/brig-work` takes one Task and stops; `/brig-work loop` takes Task after Task in the same interactive session. Whether the session's context is cleared between Tasks in the second case is this ticket's to decide.
- A Task's work may be a stack of Changes, so a finished Task can leave several branches in the clone.
- After a send-back the same Worker revises its Changes in place, so nothing is reset while a Task is waiting for the Operator.

Facts from [Worker provisioning](10-worker-provisioning.md) that bear on this:

- A Repository may have a host-side setup script that copies files into a new Sandbox's clone. It runs once, when the Worker is created, and the files are usually git-ignored. Whatever resets a clone between Tasks must not delete ignored files.
- A Worker may be made with no Repository. Its Sandbox has no workspace, no clone and no GitHub token, and it takes only report Tasks that name none.
- A Worker's Repository, kits, token and address are fixed at creation. There is no in-place update of `brig-worker` or the skills: after an upgrade the Coordinator refuses a Worker whose protocol version it does not support, and the fix is to remove it and add a new one.
- A Repository's registered checkout is updated from `origin` only when a Worker is created, so a Worker brings its own clone up to date from `origin` itself. For a `github.com` origin a URL rewrite to HTTPS is set inside the Sandbox.
- `brig worker remove` refuses while the Worker holds a Task unless forced.

Facts from [Getting work out](09-getting-work-out.md) that bear on this:

- Workers run in clone mode ([ADR](../../../docs/adr/0008-workers-run-in-clone-mode.md)). The host holds a Task's commits only while the Task is live: the Coordinator fetches each Change's commits as Stages report them and deletes its refs when the Task ends (pull request opened, rejected, cancelled or released). The branches in the Sandbox's own clone are untouched by that and are this ticket's to tidy.
- A fresh `/brig-work` session in the same Sandbox is handed the Task its Worker still holds, with its recorded Stage and the Operator's decision. An approved Task is then opened from the branches already in the clone, so nothing may reset the clone while a Task is held.
- A Task that updates an existing pull request may force-push, with a lease, only to the branches its dependencies handed it.
- A report may name one prototype commit, which the Coordinator keeps on the host until the host side deletes it. So resetting the clone after a report Task loses nothing the report pointed at.

## Answer

Settled with the Operator over two rounds. Term added to `GLOSSARY.md`: Session. ADR: [one Session per Task, looped from the host side](../../../docs/adr/0009-one-session-per-task-looped-from-the-host-side.md). This amends [Factory loop](07-factory-loop.md): `/brig-work loop` is removed.

### What carries from one Task to the next

- **Nothing the Worker learned.** Every newly claimed Task starts with an empty Claude context. The Coordinator hands a Task to any Worker of its Repository, so a Task must not depend on what a Worker happens to remember, and a carried context would put one Project's plan in front of a Task from another.
- **Auto-memory is off in every Worker.** It is the same carry-over by another route. The Operator's view: things like auto-memory are for the Lead. Repository knowledge belongs in the repository's own files, as Factory loop set out.
- **Git-ignored files stay.** That covers what the Repository's setup script copied in, and also build output and installed dependencies. Warm build output is the main gain from reuse; the accepted cost is that stale output can occasionally make a check pass or fail wrongly.
- **Everything outside the clone stays** (the home directory, installed tools, old transcripts). Nothing reads it on purpose and nothing cleans it.

### One Session per Task

- **A Session** is one run of Claude Code in a Worker's Sandbox. It takes at most one newly claimed Task, or carries on the Task its Worker already holds.
- **The loop is `brig worker open <name> --loop`**, a `brig` process on the host side, in the Worker's pane. The Operator's reason for choosing it: the control of the loop is deterministic, not run by an agent.
  1. **Wait.** It asks the Coordinator, over the host socket, whether the Worker holds a Task or one is claimable for it. No model runs meanwhile and the Sandbox stops by itself.
  2. **Start.** It starts a Session with `/brig-work` as the first prompt. The Operator can watch and type throughout the Task.
  3. **End.** When the Coordinator shows the Worker no longer holds a Task (completed, rejected, cancelled or released), it ends the Session and waits again.
- **A Session that dies while its Task is held** is started again and resumes the Task. `brig` gives up after repeated quick exits.
- **In the skill.** `/brig-work` takes one Task and stops. Run a second time in the same Session, it tells the Operator to start a new one. That is a rule in the skill and is not enforced.
- **Without `--loop`** nothing changes from Worker provisioning: `brig worker open <name>` runs one Session, the Operator types `/brig-work`, and the Session stays open afterwards.

### Resetting the clone

- **When.** At the start of every newly claimed Task, and never while a Task is held. Not at the end, because a Task can end with no Worker present: a cancel, a reject, a release or a closed pane.
- **What.** Uncommitted changes and untracked files are discarded, stashes dropped, every local branch deleted, and `origin` fetched with pruning. Git-ignored files are never touched.
- **Who.** `brig-worker` does it as one fixed command, and only when the Coordinator says the Task is newly claimed, never when it is being resumed. The destructive part does not rest on a model remembering what to spare.
- **So a rejected, cancelled or released Task's work** sits in the clone until that Worker's next Task begins, and is then gone. Until then the Operator can reach it with a shell in the Sandbox.
- **Hygiene, not a control.** The reset cannot undo what a steered Worker left in git hooks, git config or its home directory.

### Starting point

The skill chooses it, because it takes judgement and `gh`. Always from `origin`, never from what the clone already held, even when this Worker did the dependency itself.

- **No unmerged dependency in this Repository:** `origin`'s default branch.
- **One dependency with an unmerged pull request:** on top of its branch, or the top Change of its stack. If it has merged, the default branch.
- **A Task that updates its dependency's pull request** (review feedback, a rebase): that branch itself. The Task's description says which case it is; building on top is the default.
- **Dependencies in one line** (each built on the one before): the top one.
- **Two or more unmerged dependencies that are not in one line:** the Worker says it is stuck and merges nothing itself. The Operator merges one or re-plans.

The Coordinator cannot hold such a Task back, because it never learns whether a pull request merged ([Task model](06-task-model.md)). It can see the shape when the Task is added: `brig task add` warns, and does not refuse, when a Task depends on two pull-request Tasks in the same Repository and neither depends on the other. The shape is fine if both merge before the Task starts. The Lead's planning skill is told to put such dependencies in a line.

### When a Sandbox is thrown away

- **Brig forces it in one case only**, already decided in Worker provisioning: a Worker whose protocol version the Coordinator no longer supports.
- **Not forced by** a release, a rejection, changed kits, a changed setup script or a rotated token.
- **The Operator's rule is "if you doubt a Sandbox, recreate it".** `brig worker recreate <name>` removes the Worker and adds it again with the same name, Repository and kits.
- **A released Task may go back to the same Worker.** It restarts from an empty context and a reset clone, which is what "started again from scratch" means. To move it elsewhere the Operator stops or removes that Worker first. Excluding a Worker from a Task would be pinning, which the Task model left out of v1.

### An idle Worker

Brig does nothing by itself: no idle timeout and no automatic removal. A looping Worker waits on the host side with its Sandbox stopped, and a Worker with no pane is a stopped Sandbox that costs only disk. `brig worker list` and the board show how long each has been idle, and the Operator removes one when they choose.

### Details that follow from the above

Listed to the Operator and accepted without change.

- Auto-memory is switched off in the Sandbox's user-level Claude settings, which `brig worker add` already writes. It is the only Claude Code feature that carries learned state between sessions today.
- A Worker with no Repository gets an empty working directory for each newly claimed Task, and the previous one is deleted then.
- A reset that fails (for example `origin` unreachable) makes the Worker say it is stuck.
- `brig worker recreate` refuses while the Worker holds a Task unless forced, as `remove` does. The new Worker has a new token and port and takes the Repository's current kits, setup script and token command.
- A Session that asks for a Task and gets none, because another Worker claimed it first, is ended like any other and the loop waits again.
- A Session finishes everything it has to say about a Task before the report that completes it, since the loop ends the Session once the Task is no longer held.

### Facts found during this ticket

From Claude Code's documentation and the installed 2.1.358 binary, and `sbx run --help` (v0.57.0).

- **A session cannot clear or end itself.** No documented way exists for a skill, a hook or the model to run `/clear` or to exit the process. The Skill tool runs bundled skills but not built-in commands such as `/compact`. ([commands](https://code.claude.com/docs/en/commands.md), [skills](https://code.claude.com/docs/en/skills.md), [hooks](https://code.claude.com/docs/en/hooks.md))
- **`claude "prompt"`** starts an interactive session with that prompt and stays open. That the prompt may be a skill such as `/brig-work` is inferred, not documented. `sbx run` passes arguments to the agent after `--`. ([CLI reference](https://code.claude.com/docs/en/cli-reference.md))
- **A new session starts empty.** It loads `CLAUDE.md` files and auto-memory only. Transcripts are kept for 30 days under `~/.claude/projects/` and load only with `--continue` or `--resume`. ([memory](https://code.claude.com/docs/en/memory.md), [sessions](https://code.claude.com/docs/en/sessions.md))
- **Auto-memory** is on by default, stored at `~/.claude/projects/<project>/memory/`, and switched off with `autoMemoryEnabled: false` or `CLAUDE_CODE_DISABLE_AUTO_MEMORY=1`.
- **A long session compacts itself**, near 400K tokens on current models. ([context window](https://code.claude.com/docs/en/context-window.md))
- **Subagents** start with an empty context, can call skills and can nest three deep. The Operator cannot type into one. ([subagents](https://code.claude.com/docs/en/sub-agents.md))
- **Waiting.** A foreground command is capped at 10 minutes. A background command has no time limit in an interactive session and costs one model turn when it finishes. ([tools](https://code.claude.com/docs/en/tools-reference.md))
- **Not run.** Starting a skill from `sbx run … -- "/brig-work"`; ending a Session by ending its `sbx run` process; a Sandbox stopping and restarting between Sessions. [Provisioning trial](22-provisioning-trial.md) checks these.

### Considered and dropped

- **One long session that compacts itself**, with the loop in the skill. First agreed in Factory loop. Each Task would carry a summary of the ones before it, and a steered session would stay steered.
- **A subagent per Task from one driver session.** The Operator cannot type into a subagent.
- **A supervisor inside the Sandbox.** The untrusted side would own the loop, and it needs `sbx exec -it` to behave like `sbx run`, which nobody has checked. It is the fallback if a Session cannot be ended safely from the host.
- **Keeping auto-memory** so a Worker learns its repository. A Worker that has taught itself things would behave differently from a new one beside it.
- **Resetting at the end of a Task.** Nothing is there to do it when a Task ends without its Worker.
- **Deleting build output and dependencies between Tasks.** It gives up the main gain from reuse, and the setup script's files are ignored files too.
- **The whole reset as prose in the skill.**
- **The Worker merging two unmerged dependencies into a base of its own.** A pull request has one base, so the new one would show the dependencies' commits until they merged.
- **Refusing a Task with two parallel dependencies when it is added.** The shape is fine once both have merged.
- **A fresh Sandbox forced after a release or a rejection**, and any idle timeout.

### Passed to other tickets

- **[Factory loop](07-factory-loop.md)** (resolved, comment added): `/brig-work loop` is removed; one Session per Task.
- **[Worker provisioning](10-worker-provisioning.md)** (resolved, comment added): `brig worker open --loop`, `brig worker recreate`, auto-memory off.
- **[Task model](06-task-model.md)** and **[Getting work out](09-getting-work-out.md)** (resolved, comments added).
- **[Provisioning trial](22-provisioning-trial.md)**: the three facts above that were not run, and auto-memory staying off.
- **[GitHub hand-in trial](23-github-hand-in-trial.md)**: whether deleting a finished stack's local branches leaves `gh stack` state behind that confuses the next stack.
- **[herdr integration](12-herdr-integration.md)**: in loop mode the pane's lasting process is `brig`, and Claude Code comes and goes inside it.
- **[Board](11-board.md)**: an idle Worker and how long it has been idle; a Worker waiting in a loop as against one with no pane.
- **The Coordinator's interface** (map, not yet specified): the host-side wait the loop blocks on; an answer to "next Task" that says newly claimed or resumed, or none; the Worker reporting its starting commit, which would answer where a Task's first Change starts; when a Worker last held a Task.
- **The host CLI and the Lead's skills** (map, not yet specified): `brig worker open --loop`, `brig worker recreate`, the warning on `brig task add`, and the planning skill's rule about dependencies in a line.

## Comments

- **From [Provisioning trial](22-provisioning-trial.md).** The three facts that were not run are run, and the decision stands with one mechanism changed.
  - `sbx run --name <sandbox> -- "/brig-work"` starts an interactive Session with the skill as its first prompt, every time, and two or more `sbx run`s under one parent work, with the Sandbox stopping about 30 seconds after a Session ends and starting again in 3 to 4 seconds.
  - **Ending the `sbx run` process does not end a Session.** The terminal detaches and Claude carries on inside, for about 30 seconds if nothing else starts, and to the end of its turn if the next Session starts in that time, beside it in the same clone. The loop has to end Claude itself: `sbx exec <sandbox> pkill -TERM -x claude` (Claude and its running command stop, `sbx run` returns by itself) or `sbx stop <sandbox>`. Both left the clone intact. Which one is still to choose; [the ADR](../../../docs/adr/0009-one-session-per-task-looped-from-the-host-side.md) is corrected and no supervisor inside the Sandbox is needed.
  - A closed pane leaves Claude running the same way, so `brig worker open` should end any Claude process left in the Sandbox before it starts a Session.
  - After ending a Session `brig` has to restore the terminal (saved modes, alternate screen, pending input), and `sbx run`'s exit status is 1 however the Session ended.
  - A second Session starts with an empty context. `autoMemoryEnabled: false` stops the memory being read at the start of a Session, but a Session told to remember something still found the directory and wrote to it. Open: whether `brig-worker` deletes the memory directory when it resets the clone.
- **From [GitHub hand-in trial](23-github-hand-in-trial.md)**, run on 2026-12-28. `gh stack` keeps its stacks in `.git/gh-stack` (with `.git/gh-stack.lock` and `.git/gh-stack-operation.lock`), and deleting every local branch leaves that file listing them. A new stack with new branch names is not disturbed, but a branch name the file already holds is refused ("already part of a stack", exit 5), which is the case of a Task that updates an earlier Task's pull request on the same Worker. Deleting the three files cures it. So the reset should delete them with the branches; whether it does is put to [Provisioning leftovers](26-provisioning-leftovers.md). After the reset `gh stack init` recreates a local `main` from `origin/main` by itself.
- **From [Provisioning leftovers](26-provisioning-leftovers.md).** The three open points are settled.
  - **A Session is ended in two steps, always both**: `sbx exec <sandbox> pkill -TERM -x claude` with a wait of up to 5 seconds, then `sbx stop <sandbox>`. So every newly claimed Task starts in a Sandbox with no process left from the last one, at a cost of 3 to 4 seconds.
  - `brig worker open` holds a lock for its Worker, so a second open of the same Worker is refused. It runs the two steps before it starts a Session if the Sandbox is running, and again on its way out when a signal ends it, such as a closed pane.
  - **The reset also deletes** Claude's memory directories (`~/.claude/projects/*/memory/`) and `gh stack`'s state (`.git/gh-stack` and its two lock files). The first is the one exception to "everything outside the clone stays"; transcripts are left.
- **From [Usage export trial](30-usage-export-trial.md).** `/effort high` typed in a Session wrote `modelSettings.<model>.effortLevel` into the Sandbox's user-level Claude settings file, as a default for later Sessions. The reset at a newly claimed Task does not touch that file, so an effort level chosen during one Task carries into the next until someone changes it back. Usage shows the effort that actually ran on every row.
- **From [Coordinator interface: Worker half](31-coordinator-interface-worker-half.md).** "Newly claimed" lasts until `brig-worker` confirms the reset with a second call, so a reset that died half-way runs again the next time a Task is asked for. The starting commit is reported as the base of the first Change's implement Move, not at the claim. `brig-worker` keeps no state between invocations except the time of its last check-in.
- **From [Coordinator interface: host half](32-coordinator-interface-host-half.md).** The loop's wait is the same held call that locks the pane: `brig worker open` holds it with or without `--loop`, and it returns when the Worker's standing changes (nothing to do, a Task claimable for it, holding a Task, removed). A released Task starts its new Claim without the "sent back before" mark.

- **From [Spec open points](39-spec-open-points.md)**, settled on 2026-12-29. "Repeated quick exits" is fixed: `brig worker open --loop` gives up after 3 Sessions in a row that each ended within 60 seconds while the Task is still held.
