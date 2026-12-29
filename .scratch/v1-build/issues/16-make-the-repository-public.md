# 16: Make the repository public

**What to build:** `p-jackson/brig` is a public repository. Before that, everything that becomes readable with it has been checked: the files, `.scratch/` above all, the history, the other branches, the pull requests and the CI logs. CI then runs on GitHub's larger runners for public repositories, and pull requests from forks are checked safely.

**Spec:** [CI](../../v1-spec/spec.md#ci), which says the repository is private and changes with this ticket.

**Blocked by:** [08](08-fuzzing-in-ci-first-targets.md).

**Status:** resolved

An agent does the check, the clean-up and the workflow. The Operator decides what the check leaves open and changes the visibility.

**The check**

- [x] A secret scanner, such as `gitleaks`, has run over every commit of every branch and pull request on GitHub, and each finding is explained. The tokens in the trials are meant to be dummies; confirm that each one is.
- [x] Every file in `.scratch/` has been looked at for what a pattern does not find: personal details, account and organization ids, names of private repositories or of an employer's systems, and long passages copied from someone else's work. The trial recordings under `v1-spec/prototypes/*/data`, `logs` and `run` are included.
- [x] The titles, descriptions, comments and screenshots of all pull requests, and the logs of past Actions runs, have been looked at in the same way. They become public too.
- [x] The findings are listed under `## Comments`, without repeating anything sensitive, because this file becomes public as well.

**The clean-up**

- [x] `.scratch/` stays in the repository, because the README and the tickets link into it. What should not be public is replaced or removed there, and the links between the files still work.
- [x] Paths under the Operator's home directory are replaced with neutral ones.
- [x] The Operator has decided on whatever is a matter of taste and not of safety, such as the email address on every commit.
- [x] A real secret is revoked first, whatever else is done about it.
- [x] If something in the history has to go, stop and ask the Operator. Rewriting branches is not enough, because GitHub keeps the commits of old pull requests under `refs/pull/`. It would take a new repository, and would upset every open branch and worktree.
- [x] Branches on GitHub that are merged or abandoned are deleted, with the Operator's agreement.

**Ready for strangers**

- [x] CI runs for a pull request from a fork, through `pull_request` and never `pull_request_target`, with a read-only token and no secrets. A push to a branch of this repository still runs the checks once, not twice.
- [x] There is no `SECURITY.md`, by the Operator's decision. This ticket first asked for one.
- [x] The README says nothing about contributions, by the Operator's decision: the repository is open on principle, and not because others are expected to use it or add to it.
- [x] The spec's CI section says the repository is public.
- [x] `cargo xtask ci` passes.

**The change, by the Operator**

- [x] The Operator has read the findings and made the repository public.
- [x] In the settings: workflows from outside contributors need approval, secret scanning with push protection is on, and `main` cannot be force-pushed or deleted.
- [x] The duration of the `linux` job before and after, on the same commit, is recorded under `## Comments`.
- [x] Not here: caching `target/` or splitting the job to make CI faster still, a release, and publishing to crates.io.

## Comments

### 2026-12-29: what was known when this was written

- **Runners.** For a public repository `ubuntu-latest` has 4 processors and 16 GB of memory, against 2 and 8 GB for a private one, and its minutes are free. `macos-latest` is the same for both, and so is the number of jobs that run at once. ([Runners](https://docs.github.com/en/actions/reference/runners/github-hosted-runners), [billing](https://docs.github.com/en/billing/concepts/product-billing/github-actions), [limits](https://docs.github.com/en/actions/reference/limits).)
- **Time before.** The `linux` job took 6 minutes 11 seconds on `report-tasks` and 18 minutes 47 seconds on `fuzzing`, one run each. Nearly all of the second was `cargo xtask ci`.
- **A first look, not the check.** A search of all branches for common token formats found only a dummy. The account ids and email in the two usage trials' exports are already replaced, and the README of the account reach trial says the same of its data. What it did find: paths under the Operator's home directory in `prototypes/tonic-probe/run/` and three files of `research/`. No file but one `.sqlx/` query was ever deleted, so the history holds little that the files do not, though earlier versions of the files were not compared.
- **Names of organizations** the Operator belongs to stay out of the files.
- **Already in place:** the GPL-3.0 licence, a README written for strangers, actions pinned by commit, a read-only workflow token, and no Actions secrets.

### 2026-12-29: the check, the clean-up and the workflow

**Result:** no real secret, no account or organization id, and nothing in the history that has to go.

**What was checked**

- **Commits.** `gitleaks` 8.30.1 ran over all 40 commits GitHub holds: every branch, every `refs/pull/`, and the three commits that force-pushes left behind, which GitHub still serves by their id. It had 19 findings, all in the files of the trials:
  - 18 are `authorization` headers in recorded `curl` commands. The value is a made-up word set in the trial's own script and sent to a server on this machine that existed only for the trial.
  - One is the sample `Sec-WebSocket-Key` from the WebSocket RFC.
- **Token-like values it did not flag** are sbx's placeholders (`gho_sbxproxymanaged…`, `proxy-managed`), a `ghp_dummytrialvalue…` and the deliberately wrong tokens of the tests.
- **`.scratch/`.** Every file was read, the long logs and recordings by their distinct lines or values and the lock files by their package names. In the exported usage data every email and account field is replaced. The connectors, skills and plugins that the recordings name are Anthropic's, Docker's or this project's.
- **Names.** Every version of every file, the pull requests and the logs were compared with the names of the organizations and private repositories the Operator can see. The current files name one private repository, the throwaway one of [GitHub hand-in trial](../../v1-spec/issues/23-github-hand-in-trial.md).
- **Copied text.** The longest passage is about 135 words, quoted with its source, which is under GPL-3.0 as this repository is. The OpenTelemetry `.proto` files in a patch keep their Apache-2.0 headers.
- **Pull requests.** All 13 descriptions with their earlier versions, and the four screenshots. There are no comments, reviews or issues.
- **Actions.** The logs of the 28 runs that have one. The other 8 failed before a job started. There are no artifacts, secrets, variables, webhooks, deploy keys or releases.

**What was changed in `.scratch/`**

- Paths under the Operator's home directory, in five files.
- Details of how the Operator's machine signs in to GitHub and stores secrets, where a general statement does as well.
- The name of a Session's key file in the account reach trial.
- All 1077 relative links between the Markdown files were checked, with their headings.

**The workflow.** `pull_request` now starts it too, and the `linux` job runs for one only when it comes from another repository. A pull request from a branch here shows a skipped `linux` beside the one from its push. If `linux` is ever made a required check, look at that first, because GitHub counts a skipped job as passed. A real pull request from a fork has not been tried: a private repository of a personal account has none.

**Left to the Operator to decide**

- The email address on the commits. A change affects new commits only.
- The [gRPC trial](../../v1-spec/issues/28-grpc-trial.md) and `tonic-probe` show that tonic 0.14.11 turns off a limit on stream resets that its documentation says is on. A search of its tracker found no report. The Operator has since dealt with this.
- What the files say of the Operator's habits and Claude account: the plan's name, the empty `attribution` setting, how many skills and artifacts there are, and the ids of the trials' Sessions and requests. None of it gives access to anything.

**The throwaway repository** `brig-gh-trial` and its token, which the trial left for the Operator to delete, are dealt with.

**Branches.** The 11 branches on GitHub besides `main` were each the head of a merged pull request. They are deleted, with the Operator's agreement.

**Duration before:** the `linux` job took 13 minutes 48 seconds on `3c650b8`, one run.

### 2026-12-29: public

- **The settings** were read back through the API. Every workflow run from an outside contributor needs approval. Secret scanning and push protection are on, with no alerts. A ruleset on `main` refuses a force-push and a deletion, and nobody can bypass it.
- **Private vulnerability reporting is off.** This ticket first asked for it, but without a `SECURITY.md` nothing depends on it.
- **Boxes with nothing to do:** there was no real secret to revoke, and nothing in the history had to go.
- **Duration after:** the `linux` job took 8 minutes 19 seconds on `3c650b8`, against 13 minutes 48 seconds before, one run each. `cargo xtask ci` alone went from 13 minutes 24 seconds to 7 minutes 57 seconds.
- **What landed between the check and the change,** build ticket 15, was scanned in the same way and is clean.
- **Not tried:** a pull request from a real fork.
