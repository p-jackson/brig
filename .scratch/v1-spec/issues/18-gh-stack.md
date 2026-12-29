# gh stack

Type: research
Status: resolved

## Question

What does `gh stack` (GitHub's stacked pull requests) give a Worker that has to hand in one Task as several pull requests?

[Factory loop](07-factory-loop.md) decided that when a Task's work is too big for one pull request the Worker splits it into a stack, that each pull request in the stack is verified and reviewed by the Worker separately, and that nothing is opened on GitHub until the Verdict is in (and, for "Operator reviews first", until the Operator approves). The Operator prefers `gh stack` for this.

- What it is, where it lives, its version and maturity, and whether it is installed on this machine (read-only checks only: nothing is created, pushed or changed).
- Whether it has to be enabled per repository or per organisation, and what it needs from GitHub (plan, preview enrolment).
- The commands, and whether a whole stack can be created in one go from local branches that already exist, after all the work is finished.
- Whether it runs without prompts, as an agent inside a Sandbox would need.
- What credentials and token permissions it needs, and whether a fine-grained token is enough.
- How CI runs for each pull request in a stack.
- How a stack is updated when a lower pull request changes, and what a second Task that builds on an unmerged stack would have to do.
- What the Operator sees on GitHub when reviewing a stack.
- What falls back to plain `gh pr create` with chained base branches if `gh stack` is unavailable.

## Answer

Full findings, with a source and a verified / inferred / not-found tag on every claim: [../research/gh-stack.md](../research/gh-stack.md). Nothing was run: the extension was not installed and nothing was pushed or opened, so behaviour is documentation-level and source-level (`github/gh-stack` at tag `v0.3.0`).

- **What it is**: two separate things. *Stacked pull requests* is a GitHub feature (a stack object with its own number, page, CI and merge rules), generally available since 2026-10-06. `gh stack` is GitHub's official CLI extension for it, `github/gh-stack`, at v0.3.0 (2026-10-26): still 0.x and changing. The extension is optional; the feature also works from the website and the REST API. An archived 2020 Rust tool, `timothyandrew/gh-stack`, shares the name and is unrelated.
- **This machine**: `gh` 2.108.0 and git 2.56.1 meet the requirements (2.90.0 and 2.36), but **no extension is installed**, so `gh stack` does not run here yet.
- **Enablement**: none. GitHub's docs say "no setup or enablement", on all github.com plans (Enterprise Server later). The CLI still has a "not enabled for this repository" path (Stacks API 404, exit code 9). Not checked for the Operator's Repositories: `gh api repos/OWNER/REPO/stacks` answers it.
- **One go, from finished branches**: yes. `gh stack link b1 b2 b3` pushes the branches, opens a pull request for each with chained bases, and creates the stack, with no local state needed. Or `gh stack init b1 b2 b3` (adopts existing branches) then `gh stack submit --auto`. Git ancestry must already be linear; neither command rewrites it.
- **Catch**: titles and bodies cannot be passed. They come from the branch name or a lone commit, and where the Repository has a pull request template the body is the unfilled template. New pull requests are drafts unless `--open`. The cleaner recipe is `gh pr create --base <branch below>` per layer with a written title and body, then `gh stack link <pr numbers>` to group them.
- **Without prompts**: yes with the right forms (`init <branches>`, `add <branch>`, `submit --auto`, `view --json`, `merge --yes`; never `modify` or `switch`). Interactivity is decided only by whether stdout is a terminal, with no flag to force it off. On a terminal a few prompts survive the flags (stacks unavailable, first-run rerere, several remotes); pre-set `rerere.enabled`, pass `--remote`, and set `GH_STACK_NO_UPDATE_NOTIFIER=1`.
- **Before the Verdict**: `push`, `sync`, `submit` and `link` all push. GitHub's own agent skill treats `sync` as routine, so it cannot be used unchanged. Only `init`, `add`, `rebase`, `view` and navigation stay local.
- **Credentials**: it uses the GitHub CLI's token for the API and plain `git push` for branches. GitHub's permission tables list the Stacks endpoints for fine-grained tokens under Pull requests (read to list, write to create). On paper a fine-grained token with Contents: write and Pull requests: write on the one Repository is enough; not run end to end. A push-only token (no Pull requests) cannot run `submit` or `link`, so opening would move to the host.
- **CI**: workflows and rules are evaluated as if every pull request in the stack targeted the stack's base, so a `pull_request` workflow on `main` runs for each layer, and each layer needs the ones below it green to merge. A stack of N costs N runs per push to the bottom; `github.event.pull_request.stack.position` lets a workflow trim that. Unknown: whether an upper pull request's first run starts when it joins the stack or only at its next push.
- **Updating**: change the lower branch, `gh stack rebase --upstack`, `gh stack push` (one atomic force-with-lease push); CI reruns on every layer above, and approvals survive a rebase that leaves the diff unchanged. A second Task extends the top of the stack (`gh stack checkout <stack>` in a fresh clone, `add`, `submit --auto`, or `gh stack link <stack-number> <branch>`). Stacks are strictly linear and only the top can be extended, so two Tasks hanging off the same unmerged stack cannot be siblings in it.
- **What the Operator sees**: a stack map on every pull request with each layer's status and links, a diff per layer showing only that layer, and a merge box for the whole stack: one Merge lands the chosen pull request and everything below it, and a Rebase stack button fixes a non-linear stack. Nothing built in marks one layer as the risky one; a Verdict would say so in the title, body or a label.
- **Fallback**: if only the extension is missing, nothing is lost on GitHub: `gh pr create` with chained bases, then one REST call (`gh api --method POST repos/OWNER/REPO/stacks` with the pull request numbers) or the Operator accepting GitHub's banner. If the feature itself is unavailable, chained pull requests still open but upper layers get no `main`-targeted CI or rules, there is no stack map or joint merge, and retargeting and rebasing after each merge are manual.
