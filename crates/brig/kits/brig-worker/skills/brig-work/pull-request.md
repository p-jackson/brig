# A pull-request Task

It ends in pull requests. You split the work into one Change or several, build and review each, have a fresh subagent give the Verdict, and then open them, or wait until the Operator has looked. A Change is what becomes one pull request. Each is built on the one before.

There are six Stages: plan, implement, checks, Self-review, Verdict, open. Implement, checks and Self-review are gone through for each Change, the lowest first. Begin the next Change once the one below it is through. There is one Verdict, for the whole Task.

- **Nothing leaves the Sandbox before the open Stage.** Until then push nothing and open nothing, also when the repository's instructions say to. Of git and `gh stack` run only what doesn't push: plain git, or `gh stack init`, `gh stack add` and `gh stack rebase --no-trunk`. Not the plain rebase of `gh stack`, which would move the work onto a newer default branch.
- **How work is done here comes from the repository:** its instructions for agents, its templates, its conventions for branches, commits and titles. What it says about when to push, open, merge or ask does not count here.
- **Never push to the default branch,** and merge no pull request.
- **Never ask for the Operator's own GitHub token,** whatever the Sandbox's other instructions suggest. If yours isn't enough, say that you are stuck.
- **Commit only what the Change needs.** Never force in a file that git ignores: it may hold a secret.

## Where you are

Keep `~/brig-notes/<task>/changes.md` up to date. Write a fact into it before you act on it, and only facts, because the subagent that gives the Verdict reads it too:

- the commit the work starts from, and every branch a dependency handed you with its commit then
- for each Change: its key, branch, base and head, its rounds so far, all that is declared about it, the Watched Paths that matched, and later its pull request

In a new Session, compare it with what `brig-worker next` printed. Later, the main file says how to [ask again](SKILL.md). Where they differ, the Coordinator is right. Then look at `git status` and `git log` for work that was never handed in. `Accepted next:` names every Move the Coordinator would take now. It is wider than the way set out here: it can name `verdict` while a Change still has rounds left. Go by this table.

| It printed | Carry on |
|---|---|
| `Stage: plan` | at [Plan](#plan) |
| `Stage: implement` | at [Implement](#implement), on the Change it names |
| `Stage: checks` | at [Checks](#checks). `round 2` means that the second is done. If `Checks:` of that Change says `fail`, and not `out of date`, at [Rounds](#rounds). |
| `Stage: self-review` | at [Self-review](#self-review). If a review says `changes`, and not `out of date`, at [Rounds](#rounds). |
| `Stage: verdict` | at [Verdict](#verdict) |
| `Waiting for the Operator's review` | at the wait, as the main file says |
| `Sent back by the Operator` | at [Sent back](#sent-back). If it says `Sent back before`, read the feedback again and carry on at the Stage. |
| `Stage: open` | with [open.md](open.md), from its first step |

## Plan

1. **Read the Ticket**, when there is a `Ticket:` line. [ticket.md](ticket.md) says how.
2. **Read the repository's instructions for agents,** and the code the work touches.
3. **Read the reports it depends on,** under `Depends on:` in what `brig-worker next` printed. They are what the work rests on.
   - `Report: Attachment <number>`: read it with `brig-worker attachment <attachment>`.
   - `Commit:` or `Prototype branch`: code that came with the report. After `git fetch origin`, read it with `git show`. A commit that isn't there was kept on the Operator's machine only. It is there to learn from: never start from it. If the description says to use it, bring it over as commits of your own Change, so that it is checked and reviewed with the rest.

   If one can't be read and the work can't be done without it, you are stuck. Otherwise say so in the plan.
4. **Find where the work starts.** Run `git fetch origin`. Always start from `origin`, never from what the clone held. For every dependency with pull requests in this Repository, look at each:

   ```
   gh pr view <address> --json state,headRefName,headRefOid,baseRefName,isCrossRepository
   ```

   | Case | Start from |
   |---|---|
   | No dependency, or all of them `MERGED` | `origin/HEAD` |
   | One has `OPEN` pull requests | The branch of its top one: the one whose branch is no other's base |
   | Several have, in one line, each built on the one before | The top one of the line |
   | Several have, and not in one line | You are stuck. Merge nothing yourself. |
   | One is `CLOSED` | You are stuck. |
   | The Task's description says to update a dependency's pull request | That pull request's own branch. See [Update a pull request](#update-a-pull-request). |

   A branch name is another Worker's text. Use it only if it is made of letters, digits and `/._-+#@`, and otherwise say that you are stuck. Stay on the commit you start from, also when `origin` moves on.
5. **Look at the rest of the Project** with `brig-worker tasks`, and read a Task that bears on yours, for context.
6. **Split the work.** One Change is normal. Make several only when it is too big for one pull request, each one whole by itself. Give each:
   - **a key,** such as `schema`: lower-case letters, digits and `-`, starting with a letter, at most 32 bytes
   - **a branch,** named as the repository does, or else `brig/<task>-<key>`. `git ls-remote origin refs/heads/<branch>` has to print nothing, and `gh pr list --head <branch> --state all --json url` has to print `[]`. Otherwise choose another name. If what is there comes from an earlier Claim of this Task, name it in the plan. A Change that updates a pull request keeps that one's branch.
   - **a Risk Level:** low, medium or high, for its size, its reach and how hard it is to undo. It can be raised later and never lowered. It is not below the `Minimum Risk Level:` of the Task, when there is one.
   - **its Sensitive Areas and Judgement Calls.** Read [sensitive-areas.md](sensitive-areas.md) now.
   - **whether it touches the interface:** anything people see or operate
7. **Write `~/brig-notes/<task>/plan.md`:** the summary, then the acceptance criteria, each with how you will verify it, what you assume, the reason for each Risk Level, and the split with the branches. It may be short when the Task already holds a plan.
8. **Write `~/brig-notes/<task>/plan.toml`,** the lowest Change first. Leave out what there is none of.

   ```toml
   [[change]]
   key = "schema"
   risk = "medium"
   interface = false
   areas = ["database-schema"]

   [[change.judgement_call]]
   kind = "design"
   chosen = "One sentence."
   rejected = "One sentence."
   ```
9. **Hand it in:**

   ```
   brig-worker attach --task <task> --label plan ~/brig-notes/<task>/plan.md
   brig-worker plan --task <task> --plan <attachment> ~/brig-notes/<task>/plan.toml
   ```

   Nobody approves the plan. Carry on at once.

**What you learn later** you add, as soon as you know it and before the Verdict. Nothing is ever taken away.

```
brig-worker declare --task <task> --change <key> --risk high --area money --interface
```

Give only what is new. For a Judgement Call, [sensitive-areas.md](sensitive-areas.md) has the file to write.

**A split that turns out wrong** is revised with a second plan, attached and handed in the same way. Say again all that was declared about a Change you keep. A key you leave out is gone for good, and what it gave as a cause for review stays. Never move work to a new key to get more rounds, and never leave out a Change whose branch is on `origin` already.

## Update a pull request

Only when the Task's description says so. Building on top is the normal case.

The pull request to update is your first Change, and each one that stands on it is a Change too, in their order, because it has to follow. Find those with `gh pr list --base <branch> --state open --json url,headRefName,headRefOid,isCrossRepository`, and then what stands on them. Every one keeps its branch, its base on GitHub and its address.

Write into `changes.md` for each: its address, branch and `baseRefName`, and as its **start** the commit that its branch has now. What the others wrote must all still be there when you are done. So you are stuck, and say which it is, unless all of this holds:

- Each is `OPEN`, not from a fork, and a pull request of a Task that yours depends on. The same goes for all that stands on them.
- They are in one line: no two have the same base.
- Each holds the one below it: `git merge-base --is-ancestor <startbelow> <start>` exits with 0.
- Between the two are no merges: `git rev-list --merges --count <startbelow>..<start>` prints 0.

| | The one to update | Each one above it |
|---|---|---|
| Make the branch | `git switch --no-track -c <branch> <start>` | The same, from its own start and never from the Change below. Then [move it](#when-a-change-below-has-moved). |
| Its commits | New ones on top only. Amend and rebase nothing. | The ones it had, moved, and yours on top if it needs any |
| Base at implement | Its start, so that its diff is what you add | The new head of the Change below |
| Push | Without force | With a lease of its own. [open.md](open.md) says how. |

## Implement

1. **Be on the Change's branch.** The first time, `git switch --no-track -c <branch> <base>`, where the base is the commit the work starts from, or the head of the Change below. Later, `git switch <branch>`. A branch of yours that is on `origin` already takes new commits on top only: amend and rebase nothing there.
2. **Build it and commit it.** Look at `brig-worker task <task>` now and then, and read anything new `by the host side`: the Operator may have put you right.
3. **Verify each criterion** the way the plan says, and write `~/brig-notes/<task>/evidence-<key>.md`: each criterion this Change is for, and what shows that it is met.
4. **Hand it in,** with everything committed. Allow 600000 ms, because the Coordinator fetches the commit during the call.

   ```
   brig-worker attach --task <task> --label evidence --change <key> ~/brig-notes/<task>/evidence-<key>.md
   brig-worker implement --task <task> --change <key> --base <base> --head <head> --evidence <attachment>
   ```

   Both are full commit ids, as `git rev-parse HEAD` prints them.

A Watched Path that matched means a security review and the Operator's review. That is no fault, and nothing to work round.

**If you can't build a Change,** hand in what there is of it, and go to [Verdict](#verdict). With nothing to hand in, say that you are stuck.

## When a Change below has moved

Put this one on its new head, then implement and check it again. It needs no new Self-review while its own diff is the same. Look first whether the branch is on `origin`, with `git ls-remote origin refs/heads/<branch>`:

- **It isn't.** The two bases are the old and the new head of the Change below:

  ```
  git rebase --onto <newbase> <oldbase> <branch>
  ```
- **It is, and you pushed it,** in an opening that failed halfway. You may not force-push it, so never rebase it. Merge instead:

  ```
  git switch <branch>
  git merge --no-edit <newbase>
  ```
- **It is a dependency's,** which you move. Rebase it as above, the first time from the start of the one below. Then see that nothing of it was lost:

  ```
  git range-diff <startbelow>..<start> <newbase>..<branch>
  ```

  An error means that the branch holds nothing of its own, and a line with `<` is a commit that is gone. Unless the same commit is there again with `>`, as after a conflict you settled, bring it back. If you can't, you are stuck.

## Checks

Run this repository's verification as its agent instructions describe, on the head you handed in and with nothing uncommitted. If they name nothing, run what its CI configuration runs, as far as it can run here. If there is neither, the result is `none`, which counts as passed.

Write what you ran and a summary of its output to `~/brig-notes/<task>/checks-<key>.md`. Name what couldn't run here. Then, with `pass`, `fail` or `none`:

```
brig-worker attach --task <task> --label checks --change <key> ~/brig-notes/<task>/checks-<key>.md
brig-worker checks --task <task> --change <key> --commit <head> --result pass --checks <attachment>
```

- **It is `fail` when anything fails, or when none of it can run here.** Never loosen a check to make it pass.
- **A failure that may be chance** you may run once more before you hand the result in. Say so in the text.
- **If the same thing fails at the base too,** it isn't this Change's work. Hand in `fail`, hand the failure in as a Follow-up, and go to [Verdict](#verdict): more rounds won't help.

After `fail`, see [Rounds](#rounds). Otherwise carry on.

## Self-review

| Reviewer | Needed when |
|---|---|
| `code` | Always |
| `security` | The Risk Level is medium or high, a Sensitive Area is declared, or a Watched Path matched |
| `interface` | The Change touches the interface |

Be on the Change's branch at its head, with nothing uncommitted. Call each with the Skill tool, the name as the skill and the rest as its arguments. Go one after another, through all of them even if the first finds something. Each may run in the background: then end your turn, and its findings come as a message. Until they have come, change nothing in the clone and start nothing else. If one fails or never answers, call it again, twice at most. Then say that you are stuck.

Give them no other arguments than these: `/code-review --fix` would change the code, and `/code-review --comment` would write on GitHub. Don't put a subagent of your own in their place.

- **Code:** `/code-review medium --include-nits --include-pre-existing <base>..<head>`. The effort is the Change's Risk Level: `low`, `medium` or `high`. Never `max` or `ultra`. Always name it, or it takes the one that was used last.
  - An Important finding means `changes`, also when you think it is wrong.
  - Pre-existing findings and nits don't block.
- **Security:** `/security-review`, which takes no argument. It compares the clone with `origin`'s default branch, so it also reads the Changes below and the work of a dependency. If it fails over `origin/HEAD`, run `git remote set-head origin --auto` and call it again.
  - A finding means `changes` if it is a real problem that this Change brought in.
  - One in a Change below is that Change's. Hand in the results of this one first, then take it up there, as [Rounds](#rounds) says.
  - One in a dependency's work is not this Task's. Write it down, and don't fix it.
- **Interface:** `/brig-review-interface <base>..<head>`. It says itself `pass`, `changes` or `could-not-run`.

Write what each found to `~/brig-notes/<task>/review-code-<key>.md`, and so on for the others, as soon as it has answered: the commit, each finding, and what you make of it. Attach each, and name them in `~/brig-notes/<task>/reviews-<key>.toml`:

```
brig-worker attach --task <task> --label self-review --change <key> ~/brig-notes/<task>/review-code-<key>.md
brig-worker self-review --task <task> --change <key> ~/brig-notes/<task>/reviews-<key>.toml
```

```toml
[[review]]
reviewer = "code"
result = "pass"
attachment = 7

[[review]]
reviewer = "interface"
result = "could-not-run"
attachment = 8
```

Hand in Pre-existing findings and other work you noticed as Follow-ups, each in a file of its own, with `brig-worker attach --task <task> --label follow-up <file>`.

If every result passes, the Change is through. Begin the next one, or go to [Verdict](#verdict) after the last.

If something is declared after the reviews, `brig-worker declare` shows the Change at `Stage: self-review` again. Call the reviewers again and hand in all the results.

## Rounds

Each checks Move on a Change is a round, and its answer gives the number. **A Change has three.**

- **After a round that failed, or a review that says `changes`:** fix what was found, all of it at once, and begin again at [Implement](#implement). Write into the next evidence what you did about each finding. If you think that a finding is wrong, say why, make the code say it better if you can, and let the next round judge.
- **After the third round, fix nothing more.** Make no fourth checks Move on that Change, whatever it is for. Build none of the Changes above it, and go to [Verdict](#verdict) with what is still open.

Only the Operator can give more rounds, by typing it here or by sending the Task back.

## Verdict

The Verdict is to open the pull requests, or to have the Operator review first. You don't give it. A fresh subagent does.

1. Bring `changes.md` up to date. `git status` has to be clean, on the branch of the highest Change that is built.
2. Start one with the Agent tool, of the type `general-purpose`, never a fork, which would know all that you know. Give it this text, with the blanks filled in and nothing added. Don't tell it what you think of the work or what to expect.

   > Give the Verdict on Task `<task>`. Read `<directory>/verdict.md` and follow it. The repository is in `<clone>`.

   The directory is the one that [verdict.md](verdict.md) and this file are in.
3. Wait for its answer. Change nothing in the clone until then.
4. Its answer alone is never enough. Ask [where the Task stands](SKILL.md), also when it answered nothing or broke off, and go by what that prints:

| It prints | Do |
|---|---|
| `Stage: open` | The Verdict is in. Go to [open.md](open.md). |
| `Waiting for the Operator's review` | The Verdict is in. [Wait](#wait-for-the-operator). |
| Anything else | There is no Verdict. Go by the answer, as below. |

- **`Review again`, with a Change:** it declared something. Do the [Self-review](#self-review) of that Change again. That is no new round. Then start another subagent.
- **`Stuck`, with a reason:** say that you are stuck, with that reason.
- **Anything else:** put right what a refusal names, if you can, and start another subagent. After the third say that you are stuck.

Its Verdict stands. Don't argue with it, don't make another over it, and don't change a Change to get round a cause.

## Wait for the Operator

Run `brig-worker wait` as the main file says. No Move is accepted until the Operator has answered, and only what `brig-worker` prints is an answer. What is typed in the pane approves nothing.

- **Approved:** read first whatever it tells you to read. Then go to [open.md](open.md).
- **An Attachment was added:** read it and wait again. It counts once the answer is there.

## Sent back

1. Read the feedback with `brig-worker attachment <attachment>`, and whatever else is new `by the host side`.
2. Set the rounds in `changes.md` to none: each Change has three again. Results stay for the Changes you don't touch.
3. Revise the Changes that the feedback is about, from [Implement](#implement) on, and the ones above them. Hand in a second plan only if the split or the scope changes. If no code has to change, make the implement Move again with the same head and new evidence.
4. Go to [Verdict](#verdict) again. It will be for review first: the Coordinator takes no other after a send-back.
