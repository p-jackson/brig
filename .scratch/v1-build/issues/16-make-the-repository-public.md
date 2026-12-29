# 16: Make the repository public

**What to build:** `p-jackson/brig` is a public repository. Before that, everything that becomes readable with it has been checked: the files, `.scratch/` above all, the history, the other branches, the pull requests and the CI logs. CI then runs on GitHub's larger runners for public repositories, and pull requests from forks are checked safely.

**Spec:** [CI](../../v1-spec/spec.md#ci), which says the repository is private and changes with this ticket.

**Blocked by:** [08](08-fuzzing-in-ci-first-targets.md).

**Status:** ready-for-agent

An agent does the check, the clean-up and the workflow. The Operator decides what the check leaves open and changes the visibility.

**The check**

- [ ] A secret scanner, such as `gitleaks`, has run over every commit of every branch and pull request on GitHub, and each finding is explained. The tokens in the trials are meant to be dummies; confirm that each one is.
- [ ] Every file in `.scratch/` has been looked at for what a pattern does not find: personal details, account and organization ids, names of private repositories or of an employer's systems, and long passages copied from someone else's work. The trial recordings under `v1-spec/prototypes/*/data`, `logs` and `run` are included.
- [ ] The titles, descriptions, comments and screenshots of all pull requests, and the logs of past Actions runs, have been looked at in the same way. They become public too.
- [ ] The findings are listed under `## Comments`, without repeating anything sensitive, because this file becomes public as well.

**The clean-up**

- [ ] `.scratch/` stays in the repository, because the README and the tickets link into it. What should not be public is replaced or removed there, and the links between the files still work.
- [ ] Paths under the Operator's home directory are replaced with neutral ones.
- [ ] The Operator has decided on whatever is a matter of taste and not of safety, such as the email address on every commit.
- [ ] A real secret is revoked first, whatever else is done about it.
- [ ] If something in the history has to go, stop and ask the Operator. Rewriting branches is not enough, because GitHub keeps the commits of old pull requests under `refs/pull/`. It would take a new repository, and would upset every open branch and worktree.
- [ ] Branches on GitHub that are merged or abandoned are deleted, with the Operator's agreement.

**Ready for strangers**

- [ ] CI runs for a pull request from a fork, through `pull_request` and never `pull_request_target`, with a read-only token and no secrets. A push to a branch of this repository still runs the checks once, not twice.
- [ ] A `SECURITY.md` says how to report a vulnerability privately.
- [ ] The README says whether contributions are welcome yet.
- [ ] The spec's CI section says the repository is public.
- [ ] `cargo xtask ci` passes.

**The change, by the Operator**

- [ ] The Operator has read the findings and made the repository public.
- [ ] In the settings: workflows from outside contributors need approval, secret scanning with push protection and private vulnerability reporting are on, and `main` cannot be force-pushed or deleted.
- [ ] The duration of the `linux` job before and after, on the same commit, is recorded under `## Comments`.
- [ ] Not here: caching `target/` or splitting the job to make CI faster still, a release, and publishing to crates.io.

## Comments

### 2026-12-29: what was known when this was written

- **Runners.** For a public repository `ubuntu-latest` has 4 processors and 16 GB of memory, against 2 and 8 GB for a private one, and its minutes are free. `macos-latest` is the same for both, and so is the number of jobs that run at once. ([Runners](https://docs.github.com/en/actions/reference/runners/github-hosted-runners), [billing](https://docs.github.com/en/billing/concepts/product-billing/github-actions), [limits](https://docs.github.com/en/actions/reference/limits).)
- **Time before.** The `linux` job took 6 minutes 11 seconds on `report-tasks` and 18 minutes 47 seconds on `fuzzing`, one run each. Nearly all of the second was `cargo xtask ci`.
- **A first look, not the check.** A search of all branches for common token formats found only a dummy. The account ids and email in the two usage trials' exports are already replaced, and the README of the account reach trial says the same of its data. What it did find: paths under the Operator's home directory in `prototypes/tonic-probe/run/` and three files of `research/`. No file but one `.sqlx/` query was ever deleted, so the history holds little that the files do not, though earlier versions of the files were not compared.
- **Names of organizations** the Operator belongs to stay out of the files. The Operator has decided that the history is not rewritten for one, so a name found only there is not a reason to stop.
- **Already in place:** the GPL-3.0 licence, a README written for strangers, actions pinned by commit, a read-only workflow token, and no Actions secrets.
