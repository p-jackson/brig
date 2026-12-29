# Getting work out

Type: grilling
Status: resolved
Blocked by: 01, 07, 15, 18

## Question

How does a finished change travel from a Worker to a pull request?

- Who pushes the branch and opens the PR, given a Worker may hold GitHub credentials through sbx and already has the context for the description.
- Whether "Operator review first" is something the system enforces or only something the Worker is asked to respect, since a Worker with credentials could open a PR regardless.
- How the Operator looks at a change that is waiting for review.
- How the Operator approves it or sends it back, and how feedback reaches the Worker.

Facts from the sbx research that bear on this:

- Commits leave a clone-mode Sandbox in one of two ways: the host runs `git fetch sandbox-<name>` while the Sandbox is running, or the Worker pushes to `origin`. The clone is lost when the Sandbox is removed.
- sbx does not narrow GitHub scopes. "May push but may not open a PR" needs a fine-grained token without pull-request permission, and SSH agent forwarding would have to be dealt with as well.
- So "Operator review first" can be enforced, but only by setting up credentials for it; by default it would rest on the Worker's good behaviour.

Facts from [the sbx trial](15-sbx-trial.md) that bear on this:

- `git fetch sandbox-<name>` works from a detached host process with no terminal and brings every branch. It fails while the Sandbox is stopped and does not start it, and a Sandbox stops about 30 seconds after its last command ends. A fetch therefore has to happen while a command is running in the Sandbox, or right after one that starts it.
- Fetched branches are also kept under `refs/sandboxes/<name>/` in the host repo and survive removal of the Sandbox.
- A stored `github` secret reaches a plain claude Sandbox with no extra kit, scoped to one Sandbox if set with `--sandbox`. The token from `gh auth token` has full `repo` scope.
- SSH agent forwarding is confirmed: a Sandbox created from a shell with `SSH_AUTH_SOCK` set can authenticate to `ssh.github.com:443` with the Operator's keys. Created without it, there is no agent inside.
- `gh pr create` goes through GitHub's GraphQL endpoint, so a network path rule cannot block PR creation. Only the token's permissions can.
- The clone has no git identity set; a Worker must set one before committing.

Facts from [the Task model](06-task-model.md) that bear on this:

- A pull-request Task completes when its pull request is opened or updated; the Coordinator never tracks merges ([ADR](../../../docs/adr/0001-task-completes-when-pr-opens.md)). One Task may open a stack.
- After a Verdict of "Operator reviews first" the Worker keeps its claim and waits. The Operator's decision (approve, send back with feedback, reject) is recorded in the Coordinator by the host side; how it reaches the waiting Worker is this ticket's to decide. Feedback is an Attachment.
- Review feedback from GitHub, or a rebase, is a new Task that depends on the original, possibly taken by a different Worker in a different Sandbox. It is handed the pull request and branch, which are on `origin` by then.
- A dependent Task may start while its dependency's pull request is unmerged, and stacks on that branch.
- A released Task starts again from scratch, so anything not pushed from the old Sandbox is lost.
- A report Task produces no pull request: its report is an Attachment held by the Coordinator.

Facts from [Trust boundary and Worker auth](08-trust-boundary-and-worker-auth.md) that bear on this:

- A Worker is never created with a forwarded SSH agent, so the stored GitHub token is its only route to GitHub and the only credential left to scope.
- Approve can be given only on the board, never through the host CLI, so a Lead cannot approve. Send back, reject, guidance and release are in the host CLI as well.
- A pull request URL or branch name reported by a Worker is the Worker's own claim. Whether the Coordinator checks it before completing the Task and unblocking dependents is this ticket's to decide.
- A Worker reads its Task's state from the Coordinator on its own port, so the Operator's decision can reach a waiting Worker that way.

Facts from [Factory loop](07-factory-loop.md) that bear on this:

- A pull-request Task's work is one Change or a stack of them, each becoming one pull request. The Operator prefers `gh stack` for a stack ([gh stack](18-gh-stack.md) has the facts).
- Each Change is checked and reviewed by the Worker separately, but there is one Verdict per Task, and nothing is opened on GitHub before it. A stack waits for the Operator as a unit.
- The Verdict names which Changes the Operator needs to read. How the Operator looks at one Change of an unopened stack is this ticket's to decide.
- After a send-back the Worker revises the Changes the feedback touches and rebuilds the ones above them.
- Claude Code's built-in security review needs an `origin` remote and compares against its default branch.
- Workers are interactive sessions in host panes, so the Operator can also type into a waiting Worker.

Facts from [External Tickets](13-external-tickets.md) that bear on this:

- When a Task has a Ticket, the pull request must mention it in a way the tracker picks up, because that mention is the only thing that updates the Ticket. By default it uses a closing word ("Fixes ENG-123"); a Task marked "part of" its Ticket uses a non-closing one ("Part of ENG-123"). The Repository's own pull request conventions decide the wording.
- Brig itself writes nothing to a Ticket.

## Answer

Settled with the Operator over six rounds. No terms were added to `GLOSSARY.md`. ADRs: [Workers push and open their own pull requests](../../../docs/adr/0007-workers-push-and-open-their-own-pull-requests.md) and [Workers run in sbx clone mode](../../../docs/adr/0008-workers-run-in-clone-mode.md). The wording of [approve exists only on the board](../../../docs/adr/0003-approve-only-on-the-board.md) and [checks and Self-review run inside the Worker](../../../docs/adr/0004-checks-and-self-review-run-inside-the-worker.md) was corrected to match.

### Who pushes and opens

- **The Worker does.** It pushes its branches and opens its pull requests itself. sbx already carries GitHub credentials into a Sandbox, the Worker has just run the repository's verification, and the repository's git hooks run where the Worker is. A push from the host side would run pre-push hooks on the Operator's machine in a checkout holding Worker-written code.
- **"Operator reviews first" is not enforced against a Worker that ignores it.** A steered Worker can push and open at any time. What still holds: nothing merges without the Operator.
- **The token is the control on reach.** Each Worker holds a fine-grained token limited to its one Repository: contents and pull requests write, issues read, no Workflows permission. The Operator creates it once per Repository, not per Worker, and Brig sets it on each of that Repository's Sandboxes with `sbx secret set github --sandbox`. A Repository is registered with a command that prints its token ([Worker provisioning](10-worker-provisioning.md)), and Brig does not insist on one kind, so the full `gh auth token` (every repository the Operator can reach, plus gists) is the fallback where an organisation blocks fine-grained tokens.
- **Settled twice.** Worker provisioning, in a parallel session, first chose one token for everything, stored globally in sbx, and this answer was rewritten for a while to match. The Operator then decided for a token per Repository, as first agreed here.
- **Without the Workflows permission GitHub refuses a push that changes workflow files.** A Task that must change CI gets stuck at the push, and the Operator pushes it by hand.
- **Identity.** Commits carry the Operator's git name and email, and any Claude credit on commits and pull requests follows the Operator's own Claude attribution settings; Worker provisioning copies both from the host when the Worker is made. Pull requests are opened under the Operator's own GitHub account, so on a Repository that requires an approving review someone else must approve. A machine account is supported only by pointing Brig at a different credential.

### Clone mode

- **Workers run in sbx clone mode.** Earlier tickets assumed it; this one decided it. The Operator's own use of sbx had been direct mount, where the working directory is shared with the host, and gave that up for Workers with some reluctance.
- **What it costs.** The host sees a Worker's commits only, by fetching while the Sandbox runs. Uncommitted work is visible only from inside: a shell in the Sandbox (`sbx exec -it <name> bash`) or the Worker's pane.
- **Why not direct mount.** It would put a `.git` directory the Worker can write on the host. One config line there runs a program on the Operator's machine at the next git command in that directory, whether from the Operator, a git-aware prompt, an editor or the Coordinator.

### What the Coordinator does with a Worker's commits

- **It fetches them.** Whenever a Stage move reports a commit id, the Coordinator fetches that Change's commits from the Sandbox into the Repository's registered checkout, the clean one the Operator made and Sandboxes are created from. The Worker's request is in flight at that moment, so the Sandbox is running.
- **So the Coordinator runs git.** A Stage move arrives with nobody at the host CLI, so the fetch, the path check and the tidy-up are the Coordinator's, and git's fetch from a Sandbox goes through the `sbx` binary. Making and removing a Sandbox stays with the host CLI, as [Worker provisioning](10-worker-provisioning.md) sets out.
- **Hidden refs, never branches.** In that checkout the commits are kept under refs named by Task and Change (for example `refs/brig/<task>/<change>`). Nothing is fetched into the Operator's own working repository.
- **It refuses "open the pull request" for causes it can see.** The Task was sent back before (already decided); the Worker's own values name a cause (a Risk Level of high, or a Sensitive Area on any Change); or a Change touches a path that matches a path rule. A minimum Risk Level of high, set by the host side, is therefore the way to force the Operator's review of a Task.
- **Path rules.** Brig ships default patterns, and a Repository's registration may add its own. Both are held in the Coordinator. This is the one exception to Factory loop's "nothing is stored per Repository": that decision was about how work is done, and this is a control on what the Operator sees. Rules kept in the repository could be edited by the Change being checked.
- **What this catches.** A Worker that misjudges, not one that ignores the Coordinator.
- **No calls to GitHub.** The Coordinator works on fetched commits and on what the Worker reports.

### Reading a waiting change

- `brig review <task>` (name not final) creates a worktree beside the Repository's registered checkout, at the Change's commit, with a detached HEAD, and prints its path. The Operator opens it with their own tools: an editor, a diff tool, a host Claude session.
- The worktree belongs to the registered checkout, whose `.git` no Worker can write, so running git in it is safe. The files in it are still Worker-written. It is a separate directory, so the registered checkout stays clean for the check Brig makes before creating a Sandbox.
- The worktree is current to the Worker's last reported commit, before the Verdict as well as after.
- If the Operator wants a Change in their own checkout they fetch the ref from the registered checkout by hand.

### The Operator's decision

- **One channel.** The waiting Worker learns the decision only from the Coordinator, through a Worker CLI command that blocks on the Worker's own port until the Task's state changes. The skill runs it again when it times out.
- **Feedback** on a send-back arrives as an Attachment.
- **The pane does not decide.** What the Operator types there may help the Worker but never counts as approve, send back or reject.
- **A Worker that is gone.** A fresh `/brig-work` session in the same Sandbox is handed the Task its Worker still holds, with its recorded Stage and the Operator's decision, and carries on. For an approved Task that means opening the pull requests from the branches already in the clone. The board shows an approved Task whose Worker has not checked in as "approved, not yet opened".

### Opening

- **Before the Verdict:** local commands only. Plain git, or `gh stack init`, `add` and `rebase`. Nothing that pushes.
- **After "open the pull request" or the Operator's approval:** push, then `gh pr create --base <the Change below>` for each Change with a written title and body, then `gh stack link` to group a stack.
- **The kit** carries the `gh stack` extension. If it is missing the Worker falls back to one REST call that creates the stack.
- **Draft or ready.** A pull request opened unattended is a draft, so code owners are not asked to review work the Operator has not seen. One the Operator approved on the board opens ready for review.
- **The body** follows the Repository's pull request template, mentions the Ticket as External Tickets set out, and for a stack says which Change the Verdict flagged.

### What an approval covers

- The Verdict names a commit id for each Change. An approval, and equally an unattended "open the pull request", covers exactly those commits.
- When the Worker reports its pull requests it gives each one's head commit, and the Coordinator refuses the report if a commit differs from the Verdict's.
- **Shape only.** The Coordinator checks that there is one pull request per Change and that each URL is in the Task's Repository. A false report wastes one dependent Worker's time, which then says it is stuck; it lets nothing out.
- **A failed push.** If the fix needs new commits (a pre-push hook, branch protection) the Worker goes back through checks and gives a new Verdict, which returns to the Operator if the first one did. If commits cannot fix it (the token may not change workflow files, GitHub is unreachable) the Worker says it is stuck and the approval stands.

### Report Tasks

- A report from a Worker that has a Repository may name one commit. The Coordinator fetches it and keeps it under a hidden ref until the host side deletes it, and `brig review` works on it as for a waiting change. Nothing leaves the machine.
- Only when the Task's description asks for it, the Worker also pushes the prototype to a branch on `origin` and the report names that branch. There is no pull request, no Verdict and no approval step.
- This amends the Task model: a report Task never opens a pull request, and pushes a branch only when the host side asked for one.

### Tidy-up

- **When a Task ends** (pull request opened, rejected, cancelled or released) the Coordinator deletes its hidden refs and any review worktree. Once a pull request is open the branch is on `origin`.
- **When a Worker is removed** `brig worker remove` deletes sbx's leftover refs for its Sandbox (`refs/sandboxes/<name>/`).
- **A review worktree the Operator has edited** is never deleted. It is kept and listed, and `brig` says it is there.
- **A report's prototype commit** is the exception: kept until the host side deletes it.
- The commits themselves go with git's ordinary garbage collection. Branches inside the Sandbox's own clone are [Sandbox reuse](16-sandbox-reuse.md)'s.

### Details that follow from the above

Not put to the Operator one by one; they follow from what was agreed, and the tickets named settle the rest.

- A Stage move whose commit the Coordinator cannot fetch is refused.
- A path rule is applied to each Change's own diff. How the Coordinator learns where a Task's first Change starts (a value the Worker reports, or a dependency's recorded commit) is the Coordinator's interface's to settle.
- A Task that updates an existing pull request (GitHub review feedback, a rebase) may force-push, with a lease, only to the branches its dependencies handed it. This is a rule in the skill; the token cannot express it.
- Reject cancels the Task; the Worker learns it from the same blocking command.

### Facts found during this ticket

- **sbx has two workspace modes** ([usage](https://docs.docker.com/sandboxes-cli/usage/), [git workflows](https://docs.docker.com/sandboxes-cli/workflows/git/), [isolation](https://docs.docker.com/sandboxes/security/isolation/)). Direct mount is the default for `sbx run`: "The agent has read-write access to your working tree, and changes appear on your host immediately." In clone mode "The agent works on a private clone that lives inside the sandbox" and "Writes to the clone never reach your host." The docs give no host path for the clone and no setting that puts it in a host directory. Extra workspace arguments are always direct mounts, even in clone mode.
- **Git's own manual** (`git(1)`, SECURITY, 2.56.1): "it is not safe to run Git commands in a .git directory (or the working tree that surrounds it) when that .git directory itself comes from an untrusted source." Fetching from one is the supported way to read it.
- **A token stored for one Sandbox takes effect in a running Sandbox at once** ([sbx trial](15-sbx-trial.md)).
- **Not run.** That a fine-grained token without the Workflows permission is refused a push changing workflow files (GitHub's documented behaviour); a real push, `gh pr create` and `gh stack link` from a Sandbox; a pre-push hook inside one. [GitHub hand-in trial](23-github-hand-in-trial.md) checks these.

### Considered and dropped

- **The host side pushes and opens**, with Workers holding a read-only token. It would enforce "Operator reviews first" and tie approval to commits by construction. Dropped for the reasons under "Who pushes and opens".
- **A write token lent at release** and removed afterwards. More credential handling, and while the Worker holds the token it can still push anything.
- **One GitHub token for everything, stored globally in sbx.** Chosen first in Worker provisioning and dropped by the Operator: a Worker made for one Repository could push to any other Repository the token covers.
- **Direct mount into a directory Brig creates per Worker.** A live view of uncommitted files, at the price of a Worker-written `.git` on the host.
- **Fetching Changes into the Operator's own working checkout.** Brig would be adding and deleting refs in a repository the Operator works in.
- **Path rules kept in the repository.** The Change under check could edit them.
- **The Coordinator checking a reported pull request against GitHub.** It would be the Coordinator's only GitHub call, to guard against a waste of time.
- **A diff viewer on the board** as the way to read a change. The Operator's own tools are better readers; whether the board shows more than a summary is [Board](11-board.md)'s.

### Passed to other tickets

- **[Worker provisioning](10-worker-provisioning.md)** (resolved in parallel, comment added): the Coordinator does run git against a registered checkout; the registered checkout also holds the fetched refs; `brig worker remove` deletes sbx's leftover refs for the Sandbox; a token per Repository, set on each of its Sandboxes.
- **[Sensitive Area list](19-sensitive-area-list.md)**: the default path patterns; what the path rules are called; whether a path match also adds the security review, since the Coordinator knows of a match before Self-review starts.
- **[Board](11-board.md)**: "approved, not yet opened"; which cause forced a review, with the rule and files for a path match; the commits an approval covers; where `brig review` put a worktree; kept prototype commits.
- **[Sandbox reuse](16-sandbox-reuse.md)**: a fresh session resumes the Task its Worker holds; the Coordinator's refs go when a Task ends but the clone's branches stay; a prototype commit is safe on the host once the report is in.
- **[Engineering baseline](14-engineering-baseline.md)**: the Coordinator runs git against a Repository's registered checkout (fetch from a Sandbox, list changed paths, worktrees, refs) and matches path patterns.
- **[GitHub hand-in trial](23-github-hand-in-trial.md)** (new): the facts above that were not run.
- **The Coordinator's interface** (map, not yet specified): the blocking wait for a decision, the completion report with head commits, a session picking up a held Task, a report naming one commit, and where a first Change starts.
- **The host CLI and the Lead's skills** (map, not yet specified): `brig review`, path rules and a token command when registering a Repository, listing edited review worktrees, deleting a kept prototype commit.

## Comments

- **From [Worker provisioning](10-worker-provisioning.md).** The two tickets were settled in parallel and disagreed on the GitHub token; the Operator decided it afterwards and the answer above was put back to one token per Repository. Also from that ticket: the token source is a command that prints the token, named when the Repository is registered; a Worker made with no Repository has no GitHub token; for a `github.com` origin Brig sets a git URL rewrite to HTTPS inside the Sandbox; a Repository on another host takes report Tasks only, so a report there cannot push its prototype branch; the registered checkout is one the Operator makes for Brig and does not work in, checked clean before each Sandbox; Claude credit follows the Operator's host `attribution` setting, which is empty on this machine; `gh stack` comes from its own kit; `brig worker remove` refuses while the Worker holds a Task unless forced.
- **From [Sandbox reuse](16-sandbox-reuse.md).** The branches in a Sandbox's own clone are deleted when its Worker starts its next newly claimed Task, never while a Task is held, so an approved Task can still be opened from them. A rejected, cancelled or released Task's work stays in the clone until then. A Task always starts from `origin`, and one that updates its dependency's pull request checks out that branch from `origin`.
- **From [Provisioning trial](22-provisioning-trial.md).** Two facts about the Repository's token. A token stored as a command is cached by sbx for 55 minutes and survives a Sandbox restart, so a rotated token reaches a running Worker only at the next refresh, or at once if the secret is removed and stored again. And sbx's own instructions inside every Sandbox tell the agent, when a push fails for lack of credentials, to ask the user to store their `gh auth token` for that Sandbox, which would replace the Repository's limited token with the Operator's full one. The `brig-work` skill should tell a Worker to say it is stuck instead.
- **From [GitHub hand-in trial](23-github-hand-in-trial.md)**, run on 2026-12-28. Nothing above is contradicted: a Worker pushed through the HTTPS rewrite, ran a pre-push hook inside its Sandbox, and opened draft pull requests and stacks with a fine-grained token of the shape set out here, with and without the `gh stack` extension. Two facts above need correcting. **Workflow files:** GitHub refuses a push that adds or edits one, naming the file, but accepts a push that only deletes one, so a deletion has to be caught by a path rule. **"Local commands only":** `gh stack init`, `rebase` and `view` read from GitHub (a pull request lookup per branch, and plain `rebase` also fetches); none pushes, so "nothing that pushes" holds, and `gh stack add` makes no request. Also: a commit id is fetched directly from a Sandbox, even one no branch reaches, and only a fetch by id leaves no stray refs; a multi-branch push is refused per branch unless it is `--atomic`; an idle Session keeps its Sandbox up for at least 15 minutes, so the fetch works at any point in a Task.
- **From [Sensitive Area list](19-sensitive-area-list.md).** Path rules are now called **Watched Paths**. The default patterns are in that ticket. A pattern matches a file added, edited, deleted, or renamed from or to it. The host side may add patterns for a Repository and may switch off a named default. A match is told to the Worker in the answer to its implement report and also adds the security review. The Coordinator refuses "open the pull request" for one more Worker-declared cause, a **Judgement Call**.
- **From [Coordinator interface: Worker half](31-coordinator-interface-worker-half.md).** Where a Task's first Change starts is settled: the implement Move carries a base commit beside the head. The base is the Worker's word, must be an ancestor of the head, and for a Change above another must be the recorded head of the one below. The completion report is the `Opened` Move, which also gives each branch name and is accepted only in the open Stage. A fix that needs new commits is an implement Move made in the open Stage, which drops the accepted Verdict and any approval. The blocking command is `Wait`; it also returns when the host side adds an Attachment, and a stuck Worker uses it too. A Verdict may now name fewer Changes than the plan, when the Worker stopped at a Change it could not get through. Whether approve is offered then is [Coordinator interface: host half](32-coordinator-interface-host-half.md)'s.
- **From [Coordinator interface: host half](32-coordinator-interface-host-half.md).** Three amendments. A review worktree is one for each Task, at the head of its topmost built Change, under `~/.local/share/brig/review/<task>` and not beside the registered checkout; the Coordinator makes and deletes it, and running `brig review` again moves it unless the Operator edited it. Each Decision names the Verdict it answers. Approve is offered when every Change in the Verdict has a commit, even one that is not through, and not when any Change is unbuilt.

- **From [Spec open points](39-spec-open-points.md)**, settled on 2026-12-29. The rule that a new Verdict after a failed push "returns to the Operator if the first one did" is now held by the Coordinator. An implement Move in the open Stage that drops an approval marks the Claim, and "an approval was dropped" is a cause the Coordinator states itself, so only "review first" is accepted from then on. Dropping an unattended "open" Verdict marks nothing.
