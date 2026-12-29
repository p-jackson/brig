# GitHub hand-in trial

Type: task
Status: resolved

## Question

[Getting work out](09-getting-work-out.md) decided that a Worker pushes and opens its own pull requests with a fine-grained token, and that the Coordinator fetches its commits into hidden refs in the Repository's registered checkout. Several facts under that decision are documented but were never run: [the sbx trial](15-sbx-trial.md) attempted no push and no pull request, and [gh stack](18-gh-stack.md) ran nothing. Check them with one throwaway Sandbox and one throwaway GitHub repository, record what happened, and remove both.

This creates a repository and a fine-grained token on the Operator's GitHub account and changes sbx state on the Operator's machine, so the Operator approves the plan before it runs, as for the sbx trial. Creating the token is a step only the Operator can do, in GitHub's settings.

[Worker provisioning](10-worker-provisioning.md) passes its own untested facts to a Provisioning trial, which covers making a Worker and a fetch over the HTTPS rewrite but no push. The two can share one Sandbox if they are run together; this one starts where that one stops.

From inside a clone-mode Sandbox created with no SSH agent, using a fine-grained token limited to the throwaway repository (contents and pull requests write, issues read, no Workflows permission). It is stored for the one Sandbox with `sbx secret set github --sandbox`, which is also how Brig will set a Repository's token:

- `git push` to an `origin` whose URL is the SSH form, through the HTTPS rewrite Worker provisioning sets inside the Sandbox.
- A commit made with a git identity set in the clone, and a pre-push hook running inside the Sandbox.
- `gh pr create --draft --base <branch below>` for each of three chained branches, then `gh stack link`. Whether this token is enough for the Stacks endpoints, and the single REST call as the fallback with the extension absent.
- Whether a push that changes a file under `.github/workflows/` is refused, and what the Worker sees.
- Whether `gh stack init`, `add` and `rebase` stay local, with no request to GitHub.
- Whether deleting a finished stack's local branches leaves `gh stack` state in the clone that confuses the next stack. [Sandbox reuse](16-sandbox-reuse.md) deletes every local branch when a Worker starts its next Task.
- What prompts `gh stack` raises in an interactive Claude Code session, and whether pre-setting `rerere.enabled` and `GH_STACK_NO_UPDATE_NOTIFIER=1` removes them.

From the host, in the checkout the Sandbox was created from:

- `git fetch sandbox-<name> <commit>:refs/brig/<task>/<change>` while a request from inside the Sandbox is in flight: whether a commit id can be fetched directly, and whether sbx still writes `refs/sandboxes/<name>/` and remote-tracking refs beside the named ref.
- `git worktree add --detach` on a fetched commit, and that removing the refs and the worktree leaves nothing behind.
- Whether an interactive Claude Code session, as opposed to `sbx exec`, keeps the Sandbox running so that a fetch works at any point in a Task.

If the Operator's organisation requires approval for fine-grained tokens or blocks them, record that, and repeat the push and pull request steps with the token from `gh auth token`.

A result that contradicts a decision in Getting work out reopens that part of it; say which.

Facts from [Worker provisioning](10-worker-provisioning.md) that bear on this:

- For a `github.com` origin Brig sets a git URL rewrite from the SSH form to HTTPS inside the Sandbox, and leaves the checkout's remote as it is. So the rewrite is the form to try first for the push.
- A Repository's token source is a command that prints the token. Whether Brig can hand that command to sbx, so the value never passes through Brig, is checked in [Provisioning trial](22-provisioning-trial.md).
- The clone gets the Operator's git `user.name` and `user.email`, and the `attribution` block from the Operator's Claude settings, which is empty on this machine: no co-author trailer.

## Answer

Run on 2026-12-28 against sbx v0.57.0, `gh` 2.108.0, git 2.56.1 and `gh-stack` v0.3.0, with one throwaway Sandbox (`brig-gh-trial`: claude, clone mode, no kit, no SSH agent) and one private repository, `p-jackson/brig-gh-trial`. Everything below was observed. The helper scripts are kept at [../prototypes/github-hand-in-trial/](../prototypes/github-hand-in-trial/).

**No decision in [Getting work out](09-getting-work-out.md) is contradicted.** Two of its facts need correcting (workflow files, and "local commands only"), and three small rules follow for the skill and `brig-worker`. They are listed under "What follows" and passed on as comments.

**The token**

- A fine-grained token limited to the one repository, with Contents and Pull requests write, Issues read and no Workflows, is enough for everything a Worker does: fetch, push, `gh pr create`, the Stacks endpoints and `gh extension install`.
- It was stored by the Operator with `sbx secret set github --sandbox brig-gh-trial` while the Sandbox was running and worked at once. Inside, `GH_TOKEN` is the placeholder and `gh auth status` reports "Token scopes: none".
- The Operator first gave it Pull requests only. With that, listing stacks and pull requests worked, reading files and issues answered "Resource not accessible by personal access token", and **both `git fetch` and `git push` failed with "Write access to repository not granted" (403)**, a misleading message for a read. `gh api repos/…` still reported `push: true`, because that field describes the account, not the token.
- Permissions edited in GitHub's settings took effect at once. The value did not change, so nothing was stored again.
- Fine-grained tokens are not blocked on the personal account. The Operator says they may also create them on an organization; whether each one needs an administrator's approval there was not looked at. The `gh auth token` fallback was therefore not run.

**Reaching `origin`**

- The clone has no credential helper. With no token stored, a fetch through the HTTPS rewrite fails asking for a username.
- With the token stored, **git needs no helper**: it sends no `Authorization` header and the proxy adds one. `url."https://github.com/".insteadOf` for `git@github.com:` and `ssh://git@github.com/`, set in the Sandbox's global git config, was all it took. `origin` keeps its SSH form and `gh` still finds the repository from it.
- `git push` of new branches worked, and GitHub credits the commits and the pull requests to the Operator's account. The commits are unsigned ("verified: false"), so a Repository that requires signed commits would refuse them.

**Identity and hooks**

- The clone starts with no `user.name` or `user.email` ([sbx trial](15-sbx-trial.md)). Set in the clone, they are what the pushed commits carry.
- A `pre-push` hook in the clone runs inside the Sandbox, as `agent`, on every push, including the push `gh stack link` makes. A hook that exits non-zero stops the push; the Worker sees the hook's output and "failed to push some refs".

**Pull requests and stacks**

- Draft pull requests and Stacks are both available on a private repository of a personal account. The Stacks endpoint answered `[]`, not 404, before anything was opened.
- **Extension absent.** Three chained branches, `git push`, `gh pr create --draft --base <branch below>` for each with a written title and body, then `echo '{"pull_requests":[1,2,3]}' | gh api --method POST repos/OWNER/REPO/stacks --input -` made a stack. So the fallback is real.
- **Extension present.** `gh stack link 5 6 7` (pull request numbers) made a stack and pushed nothing. `gh stack link s3-1 s3-2` (branch names whose pull requests already existed) first ran `git push origin --atomic` for those branches, then made the stack. In both cases titles, bodies and draft state were left as written.
- A stack takes a number from the same sequence as pull requests and issues (stacks 4, 8 and 11 beside pull requests 1 to 10). Each pull request then carries its stack number, position and size.
- `gh extension install github/gh-stack --pin v0.3.0` worked inside the Sandbox in 2 seconds, under the default policy with the fine-grained token.

**Workflow files**

- A push that **adds or edits** a file under `.github/workflows/` is refused: `! [remote rejected] wf-new -> wf-new (refusing to allow a Personal Access Token to create or update workflow '.github/workflows/new.yml' without 'workflow' scope)`. The message names the file.
- **A push that only deletes a workflow file is accepted.** The token does not stop a Worker removing CI.
- The refusal is per branch. In one ordinary push of a clean branch and a workflow branch, the clean one went through. The same push with `--atomic` was refused whole. The ordinary commits below a workflow commit can be pushed on their own.

**What `gh stack` asks of GitHub before a push**

- `gh stack add` makes no request.
- `gh stack init <branches>`, `view` and `rebase` each send a read to GitHub: one GraphQL `FindPRForBranch` query per branch (two per branch for `rebase`). Plain `gh stack rebase` also runs `git fetch origin` for the trunk and for every branch of the stack; `--no-trunk` leaves the fetches out.
- None of them pushes or writes. With GitHub unreachable, `init` and `rebase --no-trunk` still succeed.
- So "local commands only" in Getting work out is too strong for `init` and `rebase`; "nothing that pushes" holds.
- `sbx policy log` was no use for this. It counts connections per host and missed a `git ls-remote` made as a control. `GH_DEBUG=api`, which also prints every git command the extension runs, was the evidence.

**State left in the clone**

- `gh stack` keeps every stack it knows in one JSON file, `.git/gh-stack`, with two lock files beside it. A stack opened without `gh stack init` (plain git, `gh pr create`, `gh stack link <numbers>`) is not in it.
- The reset from [Sandbox reuse](16-sandbox-reuse.md) (discard changes, delete every local branch, fetch with pruning) leaves the file as it was, still listing the deleted branches.
- A new stack with new branch names is not disturbed by it. **A stack that reuses a branch name is refused**: `current branch "s2-1" is already part of a stack`, exit 5. That is the case of a later Task that updates an earlier Task's pull request on the same Worker.
- Deleting `.git/gh-stack` and its lock files cures it: `init` then adopts the branch, and `gh stack checkout <stack number>` rebuilds a stack from GitHub.
- With `main` deleted by the reset, `gh stack init` creates a local `main` from `origin/main` by itself.

**Prompts**

- Claude Code's Bash tool gives a command no terminal on stdin or stdout (checked with `[ -t 0 ]` and `[ -t 1 ]` in an interactive session). There, `gh stack init c-1 c-2` asked nothing and left rerere off without saying so, `gh stack view` printed static text, and `gh stack add` with no name failed at once ("could not read branch name: failed to set terminal mode", exit 1). Nothing blocks.
- On a real terminal the first `init` in a clone asks "Enable git rerere to remember conflict resolutions?". Answering no records `gh-stack.rerere-declined=true` in the clone. `gh stack view` opens a full-screen viewer and `gh stack add` asks for a name.
- With `rerere.enabled` set beforehand, `init`, `add -Am`, `rebase --no-trunk` and `view --short` ran on a terminal without a prompt. So pre-setting it is worth doing to get rerere, not to avoid a hang.
- No update notice was seen with or without `GH_STACK_NO_UPDATE_NOTIFIER=1`; the pinned install is excluded from that check anyway.

**Fetching on the host**

- A held request from inside the Sandbox to a host listener, which then ran `git fetch sandbox-brig-gh-trial <commit>:refs/brig/t1/c1` from a process with no terminal, worked in about 0.2 seconds.
- **A commit id can be fetched directly**: a branch tip, a commit that is no branch's tip, and a commit that no branch reaches.
- **Fetched by commit id, only the named ref is written.** Fetched by branch name (`fetch-a:refs/brig/…`), sbx's remote configuration also writes `refs/remotes/sandbox-<name>/<branch>` and `refs/sandboxes/<name>/<branch>`. `sbx create` itself leaves both for `main`.
- After `sbx rm` the remote entry is gone and `refs/sandboxes/<name>/main` stays, as the sbx trial found.

**The review worktree**

- `git worktree add --detach ../review-t1-c1 refs/brig/t1/c1` gave a worktree with a detached HEAD at the Change's commit, and the checkout stayed clean.
- After `git worktree remove` and deleting the refs: no worktree entry, no refs, a clean status. Left behind are an empty `.git/refs/brig/` directory, `FETCH_HEAD`, and the commits as unreachable objects until git's garbage collection.

**How long a Sandbox stays up**

- With an interactive Claude Code session open and idle, and nothing else touching the Sandbox, fetches worked after 1, 5 and 15 minutes.
- After `/exit`, `sbx run` returned, the Sandbox was stopped within a minute, and fetches failed with exit 128.
- So a Sandbox runs for as long as a Session does, and the Coordinator can fetch at any point in a Task. This matches [Provisioning trial](22-provisioning-trial.md), where Claude carried on inside after its `sbx run` ended.

**What follows**

- **The Coordinator fetches by commit id**, never by branch name, so no stray refs appear in the registered checkout.
- **The reset between Tasks deletes `.git/gh-stack`** and its two lock files, with the branches.
- **The skill pushes a stack with `git push --atomic`**, so a refused layer does not leave the layers below it on `origin`.
- **Before the Verdict the skill uses `gh stack rebase --no-trunk`**, or plain git. Plain `gh stack rebase` fetches the trunk and would move a Task onto a newer `main` in the middle of its work.
- **`rerere.enabled` is set when the Worker is made.** The Bash tool never gets the prompt that would switch it on.
- **Deleting workflow files has to be caught by a path rule**, since the token lets it through.
- **A wrong token shows up as a misleading git error**, so the self-check in `brig worker add` should try a read of `origin` and say what the token lacks.

**Cleanup and what is left**

The Sandbox, its secret, its network rule, the listener, the tmux server and `~/.cache/brig-gh-trial/` are removed. `sbx ls` is empty, `sbx secret ls` shows only the Operator's `anthropic` sign-in, and the policy is the default. No setting was changed. **Left for the Operator to delete on GitHub:** the repository `p-jackson/brig-gh-trial` (eight draft pull requests in three stacks, and about a dozen branches) and the fine-grained token, because this session's `gh` has no `delete_repo` scope.

**Not tested**

The `gh auth token` fallback; a fine-grained token on an organisation's repository; a Repository that requires signed commits, or has branch protection or required checks; whether a stack's upper pull requests get CI when they join (the seeded workflow never runs); a rebase conflict and rerere replaying its resolution; `gh stack` prompts with several remotes; a pull request opened ready for review rather than as a draft; a force-push with a lease to an open pull request's branch.

## Comments

- **From [herdr trial](24-herdr-trial.md).** If this trial starts Claude Code in its Sandbox: a workspace under `/tmp/claude-<uid>/` (a Claude Code scratchpad) stops Claude from starting, because that directory ends up owned by root inside. Keep the throwaway repo elsewhere, or pass `-e CLAUDE_CODE_TMPDIR=<dir>` to `sbx run`. Claude is already signed in through a global `anthropic` secret in sbx.

### 2026-12-28: trial plan (approved by the Operator as written and run; the token was first created with Pull requests only and widened in place, eight pull requests were opened in three stacks, and the `sbx policy log` comparison in check E was dropped as unreliable)

Host state read before planning (nothing changed): sbx v0.57.0. Three Sandboxes exist, `brig-prov-a`, `brig-prov-b` and `sbx-kit-builder`, all belonging to [Provisioning trial](22-provisioning-trial.md), which is running in another session; none is touched. That trial's two global custom secrets (dummy values for `httpbin.org`) are stored, so a Sandbox created now also gets `LINEAR_API_KEY_ENG` and `LINEAR_API_KEY_OPS`, which does no harm here. No `github` secret is stored. Settings are at their defaults. No `SSH_AUTH_SOCK` in this shell, but `ssh -T git@github.com` authenticates as `p-jackson` with a key on disk. `gh` 2.108.0 is signed in as `p-jackson` with scopes `gist, read:org, repo`: it can create a repository but **cannot delete one** (no `delete_repo`) and cannot push workflow files over HTTPS (no `workflow`). `gh` has no extensions. `p-jackson/brig-gh-trial` does not exist. `gh-stack` is still at v0.3.0.

**What gets created**

- On GitHub, under the Operator's personal account: one **private** repository, `p-jackson/brig-gh-trial`, seeded from the host over SSH with a README, a pull request template and one workflow that only runs on `workflow_dispatch` (so it never runs). Into it: about nine branches and six to nine draft pull requests in two or three stacks, all opened by the Sandbox. The commits carry the Operator's host git name and email, as Brig's would. GitHub may send the Operator its usual notifications for their own pull requests; nobody else is involved.
- By the Operator, in GitHub's settings: one fine-grained token, resource owner `p-jackson`, limited to `brig-gh-trial`, with Contents read and write, Pull requests read and write, Issues read (Metadata read comes with it), no Workflows, shortest expiry. The Operator stores it themselves in their own terminal with `sbx secret set github --sandbox brig-gh-trial`, so the value never passes through this session. While in the form, the Operator looks at whether an organization appears as a resource owner and what it says about approval, which answers the organisation question without a repository there.
- In `~/.cache/brig-gh-trial/` (not the scratchpad, which breaks Claude Code in clone mode): the registered checkout stand-in, cloned with its `origin` in SSH form; a small listener on `127.0.0.1:47791` that runs a `git fetch` when the Sandbox calls it; logs.
- In sbx: `brig-gh-trial` (claude, clone mode on that checkout, no kit, created with no `SSH_AUTH_SOCK`, `--memory 4g --cpus 2`). Scoped to it: the `github` secret and one network rule for `localhost:47791`. No setting is changed and no global rule or secret is added.
- Inside the Sandbox: the HTTPS rewrite (`url."https://github.com/".insteadOf` for both SSH forms) in the global git config, `user.name` and `user.email` in the clone, a `pre-push` hook, and `gh-stack` v0.3.0 installed with `gh extension install --pin` (by `sbx cp` of the release binary if that fails; how a kit carries it is Provisioning trial's question).
- Claude: about six short prompts on the Operator's sign-in, in a private tmux server (`tmux -L brig-gh-trial`).
- In this repo: `prototypes/github-hand-in-trial/` with the scripts, and this ticket's answer.

**Checks**

- A. Reaching `origin`. `git fetch` and `git push` of a new branch through the rewrite, with the fine-grained token: whether git gets a credential at all with no helper set, and what `gh auth status` and `git remote -v` show.
- B. Identity and hook. A commit with the identity set in the clone; a `pre-push` hook that leaves a marker, then one that refuses: whether it runs inside and what the push prints.
- C. Stack 1, extension absent. Three chained branches, `gh pr create --draft --base <branch below>` each with a written title and body, then the single REST call (`POST repos/…/stacks`). Whether the token is enough and whether drafts and Stacks are offered on a private repository of this account.
- D. Workflow files. A push that adds a file under `.github/workflows/`, and one that edits the seeded one: refused or not, the exact message, and whether the branch's other commits got through.
- E. Local commands. With `gh-stack` installed: `gh stack init`, `add`, `rebase` and `view` on three new branches, under `GH_DEBUG=api` and `GIT_TRACE`, compared with `sbx policy log` for the same minutes: any request to GitHub at all.
- F. Stack 2, extension present. Push, three `gh pr create --draft`, then `gh stack link`. Also `gh stack link` given branches whose pull requests already exist, to see that it does not rewrite their titles or bodies.
- G. Leftover state. Where `gh stack` keeps its state in the clone. Delete every local branch as [Sandbox reuse](16-sandbox-reuse.md) does, build a third stack from `origin/main`, and see whether `init`, `add` and `view` trip over what the first two left.
- H. Prompts. The same `gh stack` commands in a terminal (`sbx exec -it` under tmux) and through Claude Code's Bash tool in an interactive session, first on a fresh clone config, then with `rerere.enabled` and `GH_STACK_NO_UPDATE_NOTIFIER=1` pre-set.
- I. Fetch on a Stage move. From inside, a held request to the listener; the listener, a detached process with no terminal, runs `git fetch sandbox-brig-gh-trial <commit>:refs/brig/t1/c1` for a branch tip, for a commit that is no branch's tip, and for one no branch reaches. Which refs appear beside the named one (`refs/sandboxes/…`, remote-tracking).
- J. Review worktree. `git worktree add --detach` beside the checkout at a fetched commit; then delete the refs and the worktree and list what is left (`for-each-ref`, `worktree list`, `status`, the remote entry).
- K. Lifetime. With an interactive Claude Code session open and idle, and no `sbx exec` running: a fetch after 1, 5 and 15 minutes. Then the same with the session closed, as the control.

Only if fine-grained tokens turn out to be blocked for the account that owns the repository: A, C and F again with the token from `gh auth token`.

**Cleanup**

`sbx rm --force brig-gh-trial` (removes its secret, rule and git remote), the listener and the tmux server stopped, `~/.cache/brig-gh-trial/` deleted, then `sbx ls`, `sbx secret ls` and `sbx policy ls` compared with the state above, leaving Provisioning trial's entries alone. On GitHub the Operator deletes the repository (which takes its pull requests and stacks with it) and the token, since this session's `gh` cannot delete a repository.

**Stop conditions**

Stop and report instead of working around it if: sbx asks for a Docker sign-in or a change to a global policy or setting; anything would touch `brig-prov-a`, `brig-prov-b` or `sbx-kit-builder`; a step would write to any repository but `brig-gh-trial`; drafts or Stacks are refused on a private repository and the only way on is to make it public; or Claude inside the Sandbox asks for anything beyond the trial's prompts.
