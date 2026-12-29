# gh stack (v0.3.0): what GitHub's stacked pull requests give a Worker

Research for [issue 18](../issues/18-gh-stack.md). Date: 2026-12-27.

## How to read this

Every claim carries a tag:

- **[run]** observed by running a read-only command on this machine (the command is named).
- **[api]** a read-only `GET` against the public GitHub API (the call is named).
- **[repo]** stated in a documentation file of `github/gh-stack` at tag `v0.3.0` (commit `2a49e6751238633db504655d8a8eba3e433e827d`). The path is given. These files were read in full, directly.
- **[src]** read from the Go source of `github/gh-stack` at the same tag. File and function are given.
- **[doc]** stated on docs.github.com (URL given).
- **[blog]** stated in a GitHub changelog post (URL given).
- **[inferred]** my reasoning from the above; no source states it.
- **[not found]** looked for, not documented.

Two limits on the evidence:

- **Nothing was tried.** The brief forbade installing the extension, pushing, or opening anything. No `gh stack` command has been run on this machine, in a Sandbox, or against a Repository. Behaviour is documentation-level and source-level.
- **The docs.github.com and changelog pages were read through a fetch tool that returns extracts, not the raw page.** The short quotes below are what it returned. The `github/gh-stack` files were read directly and are the firmer source. Where the two disagree, both are given.

Links to source use the form `https://github.com/github/gh-stack/blob/v0.3.0/<path>`. The `github.blog/changelog/…` addresses redirect to `blog.github.com/changelog/…`, which is where the text was read.

---

## 1. What it is, where it lives, maturity

### Two things share the name "stack"

- **Stacked pull requests** is a GitHub feature: an ordered chain of pull requests in one repository that GitHub records as a *stack* object, with its own number, its own page, and its own rules for CI and merging. **[repo]** `docs/src/content/docs/introduction/overview.md`; **[doc]** https://docs.github.com/en/pull-requests/get-started/about-stacked-prs
- **`gh stack`** is a GitHub CLI extension, `github/gh-stack`, that drives that feature from a terminal and does the local branch work (creating branches in order, cascading rebases, pushing them together). **[repo]** `README.md`
- The extension is optional. The feature can be used from the website, the REST API, or plain git plus `gh pr create`. "The CLI is not required to use Stacked PRs — the underlying git operations are standard." **[repo]** `docs/src/content/docs/introduction/overview.md`; **[doc]** https://docs.github.com/en/pull-requests/reference/stacked-pull-requests ("GitHub CLI is not required.")

### Which "gh stack" is GitHub's

- GitHub's own is **`github/gh-stack`**: Go, MIT, created 2026-02-06, 1,840 stars, 227 open issues, homepage `https://gh.io/stacks`. **[api]** `gh api repos/github/gh-stack`
- The installed `gh` names it itself: `gh stack --help` prints "gh stack is available as an official extension. To install it, run: gh extension install github/gh-stack". **[run]** `gh stack --help`
- `https://gh.io/stacks` redirects to `https://docs.github.com/en/pull-requests/how-tos/stacked-pull-requests`. **[run]** fetch of the short link
- One other tool has the same name: `timothyandrew/gh-stack`, a Rust program from 2020 to 2021 that annotated chains of pull requests. It is archived (last push 2021-09-09) and unrelated. **[api]** `gh api repos/timothyandrew/gh-stack`. Graphite (`gt`), git-town, `spr`, Jujutsu and Sapling are separate stacking tools with different names; GitHub's docs say their branches can be opened as a GitHub stack with `gh stack link`. **[repo]** `docs/src/content/docs/faq.md`

### Version and maturity

- Latest release: **v0.3.0**, published 2026-10-26. Thirteen releases since v0.0.1 on 2026-04-10, none marked prerelease. **[api]** `gh api repos/github/gh-stack/releases`
- `main` is four commits ahead of v0.3.0 (last 2026-11-16). One is a behaviour fix, "Fix rebase when upstack head has moved (#614)"; the rest are dependency bumps. **[api]** `gh api repos/github/gh-stack/compare/v0.3.0...main`
- The **GitHub feature** went to public preview on 2026-07-30 ("rolling out in public preview to all repositories over the coming days") and became **generally available on 2026-10-06**. **[blog]** https://github.blog/changelog/2026-07-30-stacked-pull-requests-are-now-in-public-preview/ , https://github.blog/changelog/2026-10-06-stacked-pull-requests-generally-available/
- The **extension** is still 0.x, and v0.3.0 changed defaults (pushes became atomic) and fixed several failure cases around partly merged stacks. **[api]** release notes of v0.3.0. Reading: the server feature is GA, the CLI is young and still moving. **[inferred]**
- Prebuilt binaries are published for linux-amd64, linux-arm64, linux-arm, linux-386, darwin, freebsd and windows. **[api]** `gh api repos/github/gh-stack/releases/tags/v0.3.0`
- The repository ships an agent skill at `skills/gh-stack/` (a `SKILL.md` and three reference files), installed with `gh skill install github/gh-stack`. Its metadata says version 0.2.0. It is identical at v0.3.0 and on `main`. **[repo]** `skills/gh-stack/SKILL.md`, `README.md`. `gh skill` is itself marked "in preview and subject to change without notice". **[run]** `gh skill --help`

### This machine

- `gh version 2.108.0 (2026-12-17)`. **[run]** `gh --version`
- **No extensions are installed.** `gh extension list` prints nothing. `gh stack` is therefore not available here. **[run]** `gh extension list`, `gh stack --help`
- `git version 2.56.1`. **[run]** `git --version`
- Stated requirements disagree between sources: the repository says GitHub CLI "v2.0+ and Git 2.36+" (**[repo]** `README.md`, `docs/src/content/docs/reference/cli.md`); docs.github.com says "GitHub CLI (`gh`) version 2.90.0 or later, and Git 2.36 or later" on the CLI reference page and "Git 2.20 or later" on the quickstart (**[doc]** https://docs.github.com/en/pull-requests/reference/stacked-prs-cli-commands , https://docs.github.com/en/pull-requests/get-started/stacked-prs-quickstart). This machine satisfies the strictest reading. What `gh` and `git` versions a Sandbox image carries was not checked. **[not found]**

---

## 2. Enablement and what it needs from GitHub

- **No setting to turn on.** "Stacked pull requests require no setup or enablement." The rollout guide is about preparing existing controls, "not turn a feature on". **[doc]** https://docs.github.com/en/pull-requests/tutorials/roll-out-stacked-prs
- **Plans:** available on all github.com plans at GA; GitHub Enterprise Server "will be included in an upcoming GitHub Enterprise Server release". **[blog]** GA post (URL above)
- No repository, organisation or enterprise setting or policy to enable or disable it is described on any page read. **[not found]**
- The CLI and the REST docs still carry a "not enabled" path: the Stacks API returns `404` "if stacked PRs are not enabled for the repository", and the CLI turns that into **exit code 9**. **[repo]** `docs/src/content/docs/reference/rest-api.md`, `docs/src/content/docs/reference/cli.md` (Exit Codes); **[src]** `cmd/utils.go` `ErrStacksUnavailable`, `warnStacksUnavailable`. Whether this can still happen on github.com after GA (as opposed to on Enterprise Server, or for a token without access) is not stated. **[not found]**
- The Stacks API is live on github.com: `GET /repos/github/gh-stack/stacks?per_page=1` returned `200` with a stack numbered 580. **[api]** `gh api 'repos/github/gh-stack/stacks?per_page=1'`
- **Whether the Operator's own Repositories answer `200` was not checked** (this repo has no remote, and the brief ruled out probing). The check is one read-only call per Repository: `gh api repos/OWNER/REPO/stacks`. **[inferred]**
- Structural limits: all branches in the same repository, no forks; strictly linear (one parent, at most one child); two to 100 pull requests per stack. **[repo]** `docs/src/content/docs/faq.md`, `docs/src/content/docs/reference/rest-api.md` ("Minimum 2, maximum 100"), `skills/gh-stack/SKILL.md` (Constraints)

---

## 3. The commands

Install and update: `gh extension install github/gh-stack`, `gh extension upgrade stack`. **[repo]** `README.md`

| Command | What it does | Touches GitHub |
|---|---|---|
| `gh stack init [-b trunk] [branches...]` | Start a stack. Existing branches are adopted, missing ones created, bottom to top. Checks out the last one. | Reads only |
| `gh stack add [-A\|-u] [-m msg] [branch]` | New branch on top of the stack, optionally committing first. Must be run from the top branch. | No |
| `gh stack view [--short\|--json]` | Show the stack. `--json` is the machine-readable form. | Reads pull request state |
| `gh stack up/down/top/bottom/trunk`, `switch` | Move between layers. `switch` is a menu. | No |
| `gh stack rebase [--upstack\|--downstack\|--no-trunk\|--continue\|--abort]` | Fetch and cascade-rebase so each branch contains the one below. | Fetches; reads pull request state. Does not push. |
| `gh stack push` | Push all active branches in one atomic `git push` with per-branch `--force-with-lease`. Never creates pull requests. | **Pushes** |
| `gh stack submit [--auto] [--open] [--remote r] [--no-atomic]` | Push all branches, create a pull request for each branch that lacks one, fix bases, create or update the stack. | **Pushes, opens pull requests, creates the stack** |
| `gh stack link [--base b] [--open] [--remote r] <branch-or-pr>...` | Same end result with **no local tracking state**: push the named branches, create missing pull requests, create or extend the stack. | **Pushes, opens pull requests, creates the stack** |
| `gh stack sync [--prune] [--accept-base-change]` | Fetch, reconcile with the stack on GitHub, rebase, **push**, refresh state, link existing pull requests. Never opens pull requests. | **Pushes** |
| `gh stack checkout <stack\|pr\|url\|branch>` | Pull a stack down from GitHub and set it up locally. | Reads, fetches |
| `gh stack modify` | Reorder, drop, fold, insert, rename. Full-screen terminal UI only. | No (until the following `submit`) |
| `gh stack unstack [n] [--local]` | Remove the grouping on GitHub and locally. Pull requests and branches survive. | Changes the stack |
| `gh stack merge [n] [--yes] [--squash\|--merge\|--rebase]` | Merge a pull request and every unmerged one below it, all or nothing. | Merges |

Sources: **[repo]** `docs/src/content/docs/reference/cli.md`, `skills/gh-stack/references/commands.md`; "Touches GitHub" column for `init` and `rebase` **[src]** `cmd/init.go` (calls `cfg.GitHubClient()`), `cmd/rebase.go` (`syncStackPRs`, `git.FetchBranches`, no `git.Push`).

Local state: the stack's membership lives in `<git-common-dir>/gh-stack` inside the clone, shared by all linked worktrees. It is not a ref and does not travel with a fetch or a push. **[repo]** `docs/src/content/docs/reference/cli.md` (Worktree behavior); second half **[inferred]**.

### Can a whole stack be opened in one go, from branches that already exist, after the work is finished?

**Yes, two ways.** Neither needs the branches to have been made with `gh stack`.

1. **`gh stack link b1 b2 b3`** (bottom to top). One command: pushes the branches (non-force, atomic by default), creates a pull request for each branch that has none with the bases chained correctly, corrects a wrong base on an existing pull request, and creates the stack. It keeps no local state and is "designed for users who manage branches with other tools locally". Arguments may be pull request numbers or URLs instead of branches. **[repo]** `docs/src/content/docs/reference/cli.md` (`gh stack link`), `skills/gh-stack/references/commands.md`; **[src]** `cmd/link.go` `runLink`: stack lookup, then `pushBranchArgs`, then `createMissingPRs`, then base fixing, then stack create or add.
2. **`gh stack init [--base main] b1 b2 b3` then `gh stack submit --auto`**. `init` adopts existing branches ("There is no separate adopt mode — existence decides"); `submit` pushes all of them atomically, creates the pull requests bottom to top, and creates the stack. This leaves local tracking in place, so `rebase`, `view --json` and navigation work afterwards. **[repo]** `skills/gh-stack/references/commands.md` (init, submit), `docs/src/content/docs/faq.md` ("adopt existing branches to local tracking with `gh stack init`")

Things to know about both:

- **New pull requests are drafts** unless `--open` is passed. **[repo]** `docs/src/content/docs/reference/cli.md`; **[src]** `cmd/submit.go` `createPR` (`isDraft := !opts.open`), `cmd/link.go` `createMissingPRs`
- **Titles and bodies cannot be supplied.** "There is no flag for a custom title or body; use `gh pr edit` afterwards." `submit --auto` uses the commit subject and body when the branch has exactly one commit, otherwise the branch name with `-` and `_` turned into spaces. `link` always uses the branch name. **[repo]** `skills/gh-stack/references/commands.md`; **[src]** `cmd/submit.go` `defaultPRTitleBody`, `humanize`; `cmd/link.go` `createMissingPRs`
- **If the Repository has a pull request template, the body is the raw, unfilled template** and the commit body is dropped. With no template, a footer "Stack created with GitHub Stacks CLI • Give Feedback" is appended. **[src]** `cmd/submit.go` `generatePRBody`
- A way round both: open each pull request with `gh pr create --base <branch below> --head <branch> --title … --body-file …`, then run `gh stack link <pr> <pr> <pr>` only to group them. `link` uses pull requests that already exist as they are. **[repo]** `docs/src/content/docs/reference/cli.md` ("For branches that already have open PRs, those PRs are used"); the combined recipe is **[inferred]**.
- The push is atomic; the API steps are not. A failure part-way can leave branches pushed and some pull requests open with no stack. **[repo]** `docs/src/content/docs/reference/cli.md` ("Atomicity applies to Git branch updates, not PR or stack API operations")
- **Git ancestry has to be right before any of this.** Each branch must contain the tip of the one below, with linear history; `init` does not rewrite anything, and "Changing metadata does not change Git ancestry." **[repo]** `skills/gh-stack/references/troubleshooting.md`; **[src]** `cmd/init.go` `resolveArgBranches` (adoption checks only that the branch exists and is not already in a stack)
- With several remotes and no `remote.pushDefault`, `submit`, `link`, `push`, `sync` and `rebase` need `--remote <name>`. **[repo]** `skills/gh-stack/SKILL.md`; **[src]** `cmd/utils.go` `pickRemote`. This matters on the host, where each Sandbox adds a `sandbox-<name>` remote beside `origin` (see [issue 01](../issues/01-sbx-mechanics.md)). **[inferred]**
- GitHub's own skill advises the opposite order of work: "create the stack before writing files. Do not implement every concern on trunk and split it later." That is guidance on how to get clean layers, not a restriction: adopting finished branches is supported. **[repo]** `skills/gh-stack/SKILL.md` (Branch placement)

### What must not be run before the Verdict

`gh stack push`, `gh stack sync`, `gh stack submit` and `gh stack link` all push. `sync` is described as "the routine command", so a Worker following GitHub's skill as written would push early. Before the Verdict, only `init`, `add`, `rebase`, `view` and navigation are safe; they keep everything local apart from fetches and reads. **[repo]** `skills/gh-stack/references/commands.md` (sync step 5); the rule for Workers is **[inferred]**.

---

## 4. Running without prompts

- The extension decides whether it is interactive from **whether stdout is a terminal**, and nothing else. There is no flag or environment variable to force it off. **[src]** `internal/config/config.go` `IsInteractive` (`!c.NonInteractive && (c.ForceInteractive || c.Terminal.IsTerminalOutput())`; `NonInteractive` is set only internally)
- GitHub's skill says: "Piped, most commands error cleanly or print static text; under a PTY the same commands open a prompt or a full-screen TUI and block forever. Agent harnesses differ, so always pass the flags below instead of relying on that detection." **[repo]** `skills/gh-stack/SKILL.md` (Non-interactive use)

| Run this | Not this | Why |
|---|---|---|
| `gh stack init <branch>...` | `gh stack init` | prompts for names |
| `gh stack add <branch>` | `gh stack add` | prompts for a name, fails even when piped |
| `gh stack submit --auto` | `gh stack submit` | opens a full-screen editor on a terminal |
| `gh stack view --json` | `gh stack view` | full-screen view on a terminal |
| `gh stack checkout <target>` | `gh stack checkout` | selection menu |
| `gh stack up/down/top/bottom` | `gh stack switch` | menu only |
| `gh stack merge <target> --yes` | `gh stack merge` | wizard |
| (nothing) | `gh stack modify` | terminal UI only, no other path |

**[repo]** `skills/gh-stack/SKILL.md`

Prompts that can still appear **on a terminal even with those flags**, and what each does when stdout is not a terminal:

| Situation | On a terminal | Not on a terminal | Avoid by |
|---|---|---|---|
| Stacks API answers 404 during `submit` | "Would you still like to create regular PRs?" | exit 9 | checking `gh api repos/O/R/stacks` first |
| First `init` in a clone, rerere off | "Enable git rerere…?" | skipped silently, rerere stays off | `git config rerere.enabled true` first |
| Several remotes, no default | remote picker | error "multiple remotes configured" | `--remote` or `remote.pushDefault` |
| `sync` finds local and GitHub stacks diverged | three-way choice | prints both chains, changes nothing, **exits 0** with "Sync aborted" | check for that message |
| Stack base branch deleted and not merged | asks before dropping commits | needs `--accept-base-change` | the flag |
| `sync` with merged branches | offers to prune | prunes only with `--prune` | the flag |
| `submit` after an interrupted `modify` | asks before overwriting | not stated | never running `modify` |

**[src]** `cmd/submit.go` `runSubmit`; `cmd/utils.go` `ensureRerere`, `pickRemote`; **[repo]** `docs/src/content/docs/reference/cli.md` (`gh stack sync`), `skills/gh-stack/references/troubleshooting.md`

- Reordering or removing a layer has no prompt-free command. The documented route is `gh stack unstack`, fix the branches with git, `gh stack init …`, `gh stack submit --auto`. **[repo]** `skills/gh-stack/SKILL.md` (Constraints), `skills/gh-stack/references/troubleshooting.md`
- Exit codes are stable and documented (0 success, 2 not in a stack, 3 rebase conflict, 4 API failure, 5 bad arguments, 7 rebase in progress, 8 locked, 9 stacks unavailable). Status text goes to stderr and is not meant to be parsed. **[repo]** `docs/src/content/docs/reference/cli.md`, `skills/gh-stack/SKILL.md`
- A background check for a newer release runs on most commands and may add a notice to stderr, "including CI". `GH_STACK_NO_UPDATE_NOTIFIER=1` turns it off, network call included. Pinned installs are excluded from it. **[repo]** `docs/src/content/docs/reference/cli.md` (Updating)
- Whether Claude Code's shell tool inside a Sandbox gives commands a terminal on stdout was not tested. If it does not, the flagged forms above never block. If it does, the first three rows of the second table can still block. Piping output through another command makes stdout a non-terminal. **[inferred]**; behaviour in a Sandbox **[not found]**

---

## 5. Credentials and token permissions

### What the extension uses

- "The `gh stack` CLI uses your GitHub CLI authentication". **[repo]** `docs/src/content/docs/reference/cli.md`; **[doc]** https://docs.github.com/en/pull-requests/reference/stacked-prs-cli-commands
- It builds its API clients with GitHub's `go-gh` library, giving only the host, so the token is found the way `gh` finds it. **[src]** `internal/github/github.go` `NewClient`, `go.mod` (`github.com/cli/go-gh/v2 v2.16.2`). Inside a Sandbox `GH_TOKEN` is a placeholder that the host proxy swaps for the stored secret ([issue 15](../issues/15-sbx-trial.md)); the extension should pick it up exactly as `gh` does. **[inferred]**, not tested.
- **Pushing is plain `git push`**, so it uses whatever git transport the clone has (HTTPS with the token, or SSH with a forwarded agent), not the API client. **[src]** `cmd/submit.go` `runSubmit` (`git.Push(remote, activeBranches, true, !opts.noAtomic)`), `cmd/link.go` `pushBranchArgs`

### What it calls

**[src]** `internal/github/github.go`:

| Call | Transport | Used for |
|---|---|---|
| `GET /repos/{o}/{r}/stacks`, `…/stacks/{n}`, `…/stacks?pull_request=N` | REST | find stacks, check availability |
| `POST /repos/{o}/{r}/stacks` | REST | create the stack |
| `POST /repos/{o}/{r}/stacks/{n}/add` | REST | append to a stack |
| `POST /repos/{o}/{r}/stacks/{n}/unstack` | REST | dissolve |
| `PATCH /repos/{o}/{r}/pulls/{n}` | REST | change a pull request's base |
| `createPullRequest` | GraphQL mutation | open a pull request |
| `markPullRequestReadyForReview` | GraphQL mutation | `--open` |
| `disablePullRequestAutoMerge` | GraphQL mutation | before stacking a pull request that has auto-merge on |
| pull request and repository lookups | GraphQL queries | state |

The stack itself can only be written through REST: "The GraphQL API is read-only for stacks; there are no stack mutations." **[doc]** https://docs.github.com/en/pull-requests/reference/stacked-pull-requests-apis-and-webhooks

### Is a fine-grained token enough?

- GitHub's permission tables list all five Stacks endpoints for **fine-grained personal access tokens** under **Repository permissions for "Pull requests"**: the two `GET`s at read, the three `POST`s at write. `POST /repos/{o}/{r}/pulls` and `PATCH /repos/{o}/{r}/pulls/{n}` are in the same group at write. **[doc]** https://docs.github.com/en/rest/authentication/permissions-required-for-fine-grained-personal-access-tokens
- The same five appear for GitHub Apps under "Pull requests". **[doc]** https://docs.github.com/en/rest/authentication/permissions-required-for-github-apps (the last 8% of that page was not read)
- The endpoint page itself (https://docs.github.com/en/rest/pulls/stacks) showed no per-endpoint token section in the extract returned. **[not found]** there; the permission tables above are the source.
- Pushing branches over HTTPS needs **Contents: write**, plus Workflows: write if a pushed commit changes a workflow file. **[inferred]** from GitHub's general token model; [issue 01](../issues/01-sbx-mechanics.md) reached the same reading.
- So, on paper: **a fine-grained token limited to the one Repository with Contents: write and Pull requests: write covers `gh stack submit` and `gh stack link`.** Metadata: read comes with any fine-grained token. **[inferred]**. That the GraphQL `createPullRequest` mutation accepts such a token was not confirmed from a GitHub page in this research, and nothing was run. **[not found]**
- A classic token with `repo` works. The token `gh` holds on this machine has `gist, read:org, repo`. **[inferred]** for "works"; scopes **[api]** response header of the public `GET` above, matching [issue 15](../issues/15-sbx-trial.md).
- Merging a stack uses a separate asynchronous endpoint, `PUT /repos/{o}/{r}/pulls/{n}/merge-async`, listed under **Contents: write**. A Worker never needs it, but note that Contents: write alone is what merging requires. **[doc]** permissions page above; **[repo]** `docs/src/content/docs/reference/merge-api.md`

### What this means for the "nothing is opened until the Verdict" rule

**[inferred]** throughout:

- The split [issue 01](../issues/01-sbx-mechanics.md) proposed, a token that can push but not open pull requests (Contents: write, no Pull requests), **cannot run `gh stack submit` or `gh stack link`**: both need Pull requests: write. With that token, opening the stack has to happen on the host with the Operator's credentials.
- `gh stack link` fits the host side: it needs no local tracking state, only local branches with the right ancestry, and it pushes them itself. Branches fetched from a `sandbox-<name>` remote arrive as remote-tracking refs, so the host would first have to create local branches of the right names, and pass `--remote origin`.
- If instead the Worker's token has Pull requests: write, the Worker can run `gh stack submit --auto` itself, and the rule "not before the Verdict, not before approval" is something the Worker is trusted to follow, not something GitHub enforces.

---

## 6. CI for each pull request in a stack

- **Workflows trigger as if every pull request in the stack targeted the stack's base.** "If you have a workflow configured to run on `pull_request` events targeting `main`, it will run for **every PR in the stack** — not just the bottom one." No workflow changes are needed. **[repo]** `docs/src/content/docs/faq.md`, `docs/src/content/docs/reference/webhooks.md`; **[doc]** https://docs.github.com/en/pull-requests/reference/stacked-pull-requests , https://docs.github.com/en/pull-requests/tutorials/roll-out-stacked-prs
- **Rules are evaluated against the stack's base too**: required reviews, required status checks, CODEOWNERS and code scanning. A CODEOWNERS change in a lower pull request does not affect the ones above. **[repo]** `docs/src/content/docs/faq.md`; **[doc]** reference page above
- To merge any pull request, **all the ones below it must also pass** their checks and meet every requirement, and history between the branches must be fully linear. **[repo]** `docs/src/content/docs/faq.md`
- Cost: one workflow run per pull request per push, so a stack multiplies CI use. The event payload carries `github.event.pull_request.stack` (`number`, `size`, `position`, `base.ref`, `base.sha`), which a workflow can use to run expensive jobs only on the bottom or the top pull request. **[repo]** `docs/src/content/docs/faq.md`; **[doc]** rollout page above
- Changing a lower layer and rebasing force-pushes every branch above it, and "any CI checks are re-triggered" on each. **[doc]** https://docs.github.com/en/pull-requests/how-tos/review-pull-requests/reviewing-stacked-pull-requests
- **A gap at the moment of opening.** "A pull request is always created before it's added to a stack, so the `pull_request.opened` event never includes the `stack` object." GitHub sends a `pull_request` webhook with action `stacked` when the pull request joins the stack. **[repo]** `docs/src/content/docs/reference/webhooks.md`. But `stacked` is not among the activity types GitHub Actions lists for `pull_request`, and that page does not mention stacks. **[doc]** https://docs.github.com/en/actions/reference/workflows-and-actions/events-that-trigger-workflows . So for an upper pull request opened against a feature branch and stacked a moment later by `submit`, **whether its first workflow run starts when the stack is created, or only at the next push, is not established.** **[not found]**. This needs one trial on a throwaway repository.
- The same order means the pull request exists for a moment as an ordinary pull request against the branch below before it is in a stack. **[inferred]**
- Merge queue: the stack enters the queue together, in order, and a failed pull request is ejected with everything above it. **[repo]** `docs/src/content/docs/faq.md`

---

## 7. Updating a stack

### A lower pull request changes

The documented flow, all prompt-free:

```sh
gh stack down                 # or: gh stack checkout <branch>
git add … && git commit -m "…"
gh stack rebase --upstack     # replay every branch above onto the change
gh stack top
gh stack push                 # one atomic push, --force-with-lease per branch
```

**[repo]** `skills/gh-stack/SKILL.md` (Branch placement); **[doc]** https://docs.github.com/en/pull-requests/how-tos/create-pull-requests/managing-stacked-pull-requests

- Before anything is on GitHub, the same flow without the last line keeps a local stack consistent. **[inferred]**
- A rebase conflict exits 3 and waits: resolve, `git add`, `gh stack rebase --continue`, or `--abort` to restore every branch. `init` turns on `git rerere` so one resolution replays through the layers above, but only when run on a terminal or when `rerere.enabled` was already set (section 4). **[repo]** `skills/gh-stack/references/troubleshooting.md`; **[src]** `cmd/utils.go` `ensureRerere`
- On the website, a **Rebase stack** button in the merge box does a server-side cascading rebase and force-pushes each branch, when the stack is not linear. **[repo]** `docs/src/content/docs/guides/ui.md`
- Approvals: "Rebasing a stack doesn't count as a new, reviewable commit if the diff does not change", so approvals are kept even with stale-approval dismissal on. **[doc]** https://docs.github.com/en/pull-requests/reference/stacked-pull-requests
- Sources disagree on whether server-side rebase commits are signed: the reference page says "Rebasing the stack generates signed commits"; the managing page and the repository's UI guide say they are not signed and recommend the CLI when signatures are required; the GA post says they are signed when rules require it or an original was signed. **[doc]**, **[repo]** `docs/src/content/docs/guides/ui.md`, **[blog]**. Unresolved.

### After part of a stack merges

- Merging a pull request merges it **and every unmerged one below it**, bottom up; a middle one cannot be merged alone. Direct merges are atomic. The remaining branches are rebased by GitHub and the next pull request is retargeted to the trunk. **[repo]** `docs/src/content/docs/faq.md`
- Locally, `gh stack sync` (or `gh stack rebase`) picks this up, including after a squash merge, by replaying with `git rebase --onto`. **[repo]** `skills/gh-stack/references/troubleshooting.md`
- `gh pr merge` cannot merge a stack; `gh stack merge` or the website must be used. **[repo]** `skills/gh-stack/SKILL.md`
- Auto-merge and rule bypass: the repository's docs at v0.3.0 say both are "coming soon, but currently unavailable"; the GA post says auto-merge is "rolling out over the next few weeks" and that bypass can merge the lowest unmerged pull request; the docs.github.com reference describes both as working in that limited form. **[repo]** `docs/src/content/docs/faq.md`; **[blog]**; **[doc]**. The CLI at v0.3.0 turns auto-merge off on a pull request before adding it to a stack. **[src]** `cmd/submit.go` `ensurePR`

### A second Task that builds on a stack not yet merged

- **Extend the same stack, on top.** In a clone that still has the local state: `gh stack top`, `gh stack add <branch>`, work, then `gh stack submit --auto` adds the new pull requests to the existing stack. **[repo]** `docs/src/content/docs/reference/cli.md` ("If the stack already exists on GitHub … new PRs are added to the existing stack")
- **From a fresh clone (a new Sandbox):** `gh stack checkout <stack-number | pr-number | branch>` fetches the stack and sets it up locally; then as above. Or, with no local state at all, `gh stack link <stack-number> <new-branch>…` appends. **[repo]** `docs/src/content/docs/reference/cli.md`
- **Only the top can be extended.** The API appends to the top and is additive; nothing can be inserted or branched without unstacking and rebuilding. **[repo]** `docs/src/content/docs/reference/rest-api.md`, `skills/gh-stack/SKILL.md` ("Stacks are strictly linear … Use separate stacks for parallel work")
- **Two Tasks that both depend on the same unmerged stack cannot both join it as siblings.** The second must either go on top of the first (making it depend on the first) or form a separate stack whose trunk is the first stack's top branch (`--base <branch>`; "A stack's trunk … can be any branch in the repository"). **[repo]** `docs/src/content/docs/faq.md`; the sibling reading is **[inferred]**
- A separate stack on a feature-branch trunk has its rules and CI evaluated against that branch, not `main`, until the branch goes away. **[inferred]** from "evaluated against your stack's base branch". When that base branch is deleted after merging, GitHub moves the stack to a new base without rebasing; `sync` and `rebase` then rebase it, and need `--accept-base-change` off a terminal if the old base did not merge. Until then `push` and `submit` stop. **[repo]** `docs/src/content/docs/reference/cli.md` (Retargeted stacks)
- Pull requests added on top by a second Task can only merge after, or together with, everything below. **[repo]** `docs/src/content/docs/faq.md`
- A stack whose pull requests have all merged cannot be extended; `submit` starts a new stack rooted at the trunk. So the second Task's first check, "has the dependency merged?", decides between extending and starting fresh. **[repo]** `docs/src/content/docs/reference/cli.md`; last sentence **[inferred]**
- If the first Task's branches are rebased while the second is in progress, the second runs `gh stack rebase` (fetch and cascade, no push) to catch up. `gh stack sync` does the same but also pushes. **[repo]** `skills/gh-stack/references/commands.md`

---

## 8. What the Operator sees on GitHub

- A **stack icon** at the top of each pull request with the layer's position, and a **stack map** listing every pull request in the stack with its status, the current one highlighted, each a link. **[repo]** `docs/src/content/docs/guides/ui.md`; **[doc]** https://docs.github.com/en/pull-requests/get-started/about-stacked-prs
- **Each pull request's diff is only its own layer**: the changes between its branch and the branch below. Each is reviewed, approved or sent back independently. **[doc]** about page above, https://docs.github.com/en/pull-requests/how-tos/review-pull-requests/reviewing-stacked-pull-requests
- A **merge box that shows the whole stack's state**: what below is unapproved or failing, whether the stack needs a rebase (with the **Rebase stack** button), and one **Merge** that lands the chosen pull request and everything below it. **[repo]** `docs/src/content/docs/guides/ui.md`
- A page per stack at `<repository>/stack/<number>`. **[repo]** `docs/src/content/docs/reference/cli.md` ("Stack links open the repository's `/stack/<number>` page"). What that page shows was not read. **[not found]**
- **Add to stack** and **Unstack** controls on the map. **[repo]** `docs/src/content/docs/guides/ui.md`
- For chained pull requests that were opened without a stack, a **recommendation banner** offering to turn them into one, with a preview. **[repo]** `docs/src/content/docs/guides/ui.md`
- Also available in GitHub Mobile; not in GitHub Desktop. **[doc]** about page above
- From a terminal the Operator can `gh stack checkout <stack-number>` to get every layer locally, `gh stack view`, and `gh stack merge <pr> --yes --squash`. **[repo]** `docs/src/content/docs/reference/cli.md`
- Pull requests from `submit --auto` and `link` arrive as **drafts** unless `--open` was passed. **[repo]** as section 3
- Nothing in the feature marks one layer as needing more attention than another. A Verdict that singles out one risky pull request would have to say so with ordinary means (title, body, label, comment). **[not found]** for a built-in; the rest **[inferred]**

---

## 9. Falling back when `gh stack` is unavailable

There are two different fallbacks, because the extension and the GitHub feature are separate.

### The extension is missing, the feature works

Nothing is lost on GitHub. **[inferred]** from the sources cited per line:

- Open each pull request with `gh pr create --base <branch below> --head <branch>` (bottom one against the trunk).
- Then create the stack with the REST API through plain `gh`: `echo '{"pull_requests":[101,102,103]}' | gh api --method POST repos/OWNER/REPO/stacks --input -`, bottom to top, each base matching the head below. **[repo]** `docs/src/content/docs/reference/rest-api.md`; **[doc]** https://docs.github.com/en/rest/pulls/stacks
- Or leave them chained and let the Operator accept the recommendation banner. **[repo]** `docs/src/content/docs/guides/ui.md`
- This route also gives full control of titles and bodies, which `submit --auto` and `link` do not.
- What the Worker loses is local: the cascading rebase, the single atomic push, squash-merge-aware syncing, `view --json`. Plain git covers the first two (`git rebase --update-refs`, `git push --atomic --force-with-lease origin b1 b2 b3`). **[inferred]**, from general git knowledge, not from a source read here.

### The feature itself is unavailable (Stacks API answers 404, exit code 9)

Plain `gh pr create` with chained bases still works, but the pull requests are an informal chain, and what the stack object provides is gone:

- **CI and rules apply to the direct base.** GitHub's own description of the pre-stack problem: "Branch protection rules and CI checks often only trigger for the bottom PR in the chain". **[repo]** `docs/src/content/docs/introduction/overview.md`. So a workflow filtered to pull requests targeting `main` does not run for the upper ones, and `main`'s required reviews and checks are not evaluated on them. **[inferred]**
- No stack map, no whole-stack merge box, no one-click merge of several layers, no **Rebase stack** button. **[inferred]** as the absence of what section 8 lists
- After the bottom pull request merges, the next one has to be retargeted and rebased by hand, and a squash merge of the bottom needs `git rebase --onto` to avoid false conflicts. **[repo]** `docs/src/content/docs/faq.md` (How does squash merge work) describes the rebase; that it becomes manual is **[inferred]**
- `gh stack submit` in this state exits 9 off a terminal and, on a terminal, asks whether to create ordinary pull requests instead. **[src]** `cmd/submit.go` `runSubmit`

---

## Implications for the design

All **[inferred]**; these are readings for the Factory loop, not decisions.

- The Operator's preference is workable. A finished stack of local branches can be opened in one prompt-free step, and each pull request gets its own CI run and its own layer-only diff, which is what "verified and reviewed separately" needs on the GitHub side.
- The Worker-side skill that drives the CLI cannot be GitHub's `gh-stack` skill unchanged: that skill treats `sync` and `push` as routine, and both push. A Worker's skill needs the local subset before the Verdict (`init`, `add`, `rebase --upstack`, `view --json`, navigation) and one opening step after it.
- Who runs the opening step depends on the token. With a push-only token, or no token, it is the host; `gh stack link` (or `gh pr create` plus one REST call) is the host-side form and needs no state from the Sandbox beyond the branches. With Pull requests: write in the Sandbox, the Worker runs `gh stack submit --auto` and the gate is the Worker's obedience.
- `submit --auto` and `link` write poor titles and, where a template exists, an unfilled body. Since a Repository's pull request template is part of how work is done there, the likely shape is `gh pr create` per layer with a written title and body, then `gh stack link <numbers>` to group. That is four or five calls instead of one, still without prompts.
- The Sandbox image needs the extension installed at build time (a kit Dockerfile step, pinned to a tag), `rerere.enabled` set, and `GH_STACK_NO_UPDATE_NOTIFIER=1`. The install downloads a release binary from GitHub.
- A stack of N pull requests costs N CI runs per push to the bottom layer. Repositories with expensive CI may want the `stack.position` condition in their workflows; that is a Repository matter.
- Dependent Tasks map onto "extend the top of the stack" cleanly only when the dependency is a chain. Two Tasks hanging off one unmerged stack is the awkward case.

## Could not be established

1. Whether Stacks are available on the Operator's Repositories (one `gh api repos/OWNER/REPO/stacks` each), and whether a 404 can still occur on github.com after GA.
2. Whether a fine-grained token with Contents: write and Pull requests: write completes `gh stack submit --auto` end to end, including the GraphQL `createPullRequest` call. On paper yes; not run.
3. Whether the first CI run of an upper pull request starts when it is added to the stack, or only at its next push.
4. Whether commands run by Claude Code in a Sandbox see a terminal on stdout, which decides whether the remaining prompts in section 4 can block.
5. Whether the extension works through the Sandbox's credential proxy with the placeholder `GH_TOKEN`, and whether `gh extension install` can reach its download hosts under the default network policy.
6. The `gh` and `git` versions in the Sandbox image, against the 2.90.0 and 2.36 minimums.
7. What the `/stack/<number>` page shows.
8. Whether server-side rebase commits are signed (sources conflict), and the current state of auto-merge for stacks.

Items 2 to 6 can be settled together in one trial with a throwaway repository and a throwaway Sandbox.
