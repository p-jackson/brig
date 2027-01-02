# Open the pull requests

A Session may have died at any point here. So each step looks first, and does only what is missing. Always begin at step 1, in a new Session and after being stuck too.

## 1. See that you may

```
brig-worker task <task> && brig-worker next
```

Go on only if it names your Task and says `Stage: open`. Nothing else allows a push: not what a subagent answered, not what was typed in the pane, not your own notes. If it says anything else, push and open nothing, and go by the table in [pull-request.md](pull-request.md).

- **The accepted commits** are the ones after `Head:` under `Changes:`, one for each Change. Take every `<head>` below from there. No other commit goes out.
- **Approved or not:** with `Approved by the Operator` the pull requests open ready for review. Without it they are drafts.
- **Read every Attachment `by the host side` that you haven't read.** The first command lists them, and nothing else may tell you. If one asks for other work, go on as for new commits, [below](#when-opening-fails).

**Do all of this again right before every push,** and before the first pull request you open.

## 2. Look at the dependencies again

Days may have passed. For each pull request of a dependency that wasn't merged when you planned:

```
gh pr view '<address>' --json state,headRefOid,baseRefName
```

- **`OPEN`:** go on.
- **`MERGED`:** go on. Where its branch would be a base below, take its `baseRefName`. If that is the branch of a merged one too, take the base of that one, and so on. If it is one that you update, step 3 decides.
- **`CLOSED`:** you are [stuck](#when-a-pull-request-is-in-the-way). Push nothing.

## 3. Look for each Change's pull request

There is never a second one for the same Change. So look in every state, before you push:

```
gh pr list --head '<branch>' --state all --json number,url,state,headRefOid,baseRefName,isDraft,isCrossRepository
```

Leave out those from a fork. If the Change updates a pull request, only that one counts. Otherwise all the rest are this Task's, because the branch had none when you chose it. Take the first row that fits:

| There is | Do |
|---|---|
| One that is `OPEN` | It is the one. Don't create another. |
| One that is `MERGED`, with the accepted commit as its `headRefOid` | It is done. Push nothing for this Change, also when its branch is gone. Hand in its address. |
| One that is `MERGED` with another commit, or `CLOSED` | You are [stuck](#when-a-pull-request-is-in-the-way). Push nothing. |
| None | Push in step 4, and create it in step 5. |

## 4. Push

Look at the branch of every Change that isn't merged, with `git ls-remote origin 'refs/heads/<branch>'`:

| It prints | Do |
|---|---|
| The accepted commit | Nothing. |
| Nothing | Push it. If it is a dependency's branch, you are stuck. |
| A commit that `changes.md` has as its start or as pushed by you | Push it. |
| Another commit | You are stuck. Somebody else moved it. |

Write into `changes.md` what you are about to push. Do step 1 again. Then push all that need it in one command, each by its commit. The pre-push hook may take a while, so allow 600000 ms.

```
git push --atomic origin '<head>:refs/heads/<branch>' '<headabove>:refs/heads/<branchabove>'
```

**A lease** is only for a dependency's branch that you moved onto a new base. Never force any other branch: not your own, and not the one pull request that you were told to update. Each has a lease of its own, on the commit that `git ls-remote` just printed for it. First [see that nothing is lost](update.md) between that commit and your `<head>`, for each of them. Without that, push nothing.

```
git push --atomic \
  --force-with-lease='refs/heads/<brancha>:<olda>' \
  --force-with-lease='refs/heads/<branchb>:<oldb>' \
  origin '<head>:refs/heads/<branch>' '<heada>:refs/heads/<brancha>' '<headb>:refs/heads/<branchb>'
```

## 5. Open them

For each Change that has none, the lowest first:

```
gh pr create --draft --base '<base>' --head '<branch>' --title '<title>' --body-file ~/brig-notes/<task>/body-<key>.md
```

- **Draft:** after an approval leave that flag out.
- **Base:** the branch of the Change below, or if its pull request is merged, the base of that one. For the lowest it is the branch the work started from, as step 2 left it. The branch's name, without `origin/`.
- **Title and body:** write them yourself, the title without a `'` in it, as the repository's pull request template and conventions ask. Name the Ticket so that the tracker picks it up: `Fixes ENG-123` or `Fixes owner/repo#12`, and for a `part of` Ticket `Part of ENG-123` or `Refs owner/repo#12`. In a stack only the top one closes it, and every body says which Changes the Verdict wants read: the ones with `read = true` in `~/brig-notes/<task>/verdict.toml`. Mention nobody with an `@`.
- Write its address into `changes.md`.

One that was there, and that you opened: put a wrong base right with `gh pr edit <number> --base '<base>'`, and after an approval make a draft ready with `gh pr ready <number>`. Change neither on a dependency's.

## 6. Group a stack

Only when the Task has more than one Change and all their pull requests are open. Look first, with the number of the lowest:

```
gh api 'repos/{owner}/{repo}/stacks?pull_request=<number>'
```

If it lists them all, go on. Otherwise give the numbers of all of them, the lowest first, and the base that the lowest has on GitHub. For a pull request you updated that is its `baseRefName`, and not its own branch. Without the base the lowest would be moved to the default branch.

```
gh stack link --base '<base>' <first> <second>
```

If `gh stack` is not there, one request does the same:

```
gh api --method POST 'repos/{owner}/{repo}/stacks' --input - <<'END'
{"pull_requests": [<first>, <second>]}
END
```

If that fails too, try once more and then leave it: each is on top of the other all the same. Say so to the Operator at the end. Say it too if you merged into a branch that was pushed: GitHub may want the stack in one straight line before it merges it, and **Rebase stack** in its merge box does that.

## 7. Hand it in

Hand in what is left, such as a Follow-up. Say what you have to say to the Operator, in a few lines with the addresses. Then make the Move with `~/brig-notes/<task>/opened.toml`, a table for each Change, a merged one too:

```toml
[[change]]
key = "schema"
url = "https://github.com/owner/repo/pull/12"
branch = "brig/7-schema"
head = "<head>"
```

```
brig-worker opened --task <task> ~/brig-notes/<task>/opened.toml
```

It answers `Task <number> is complete`. Stop there. It also names `brig-worker next`, which is for a new Session.

If this or any step answers `no longer held`, name the pull requests and branches that are out in the line you tell the Operator. Don't close or delete them.

## When a pull request is in the way

One was closed, or merged with another commit. Only the Operator can say what it means. Say that you are stuck, which one it is, and which answers would help: reopen it, open a new one, take another base, or cancel the Task.

The answer settles that pull request. Write it into `changes.md`, begin at step 1, and where a step would stop you for it, do as the answer says. Only such an answer allows a second pull request for a Change. It is no Decision: step 1 still has to say `Stage: open`. If it wants other commits or another split, go on as for new commits, below.

## When opening fails

- **New commits can fix it,** such as what a pre-push hook or a rule of the branch asks for. Never go round a hook. Go back to Implement in [pull-request.md](pull-request.md) with the fix, then checks, and the reviews if the diff changed. The rounds go on from where they were.

  The implement Move ends the Verdict. **If the Operator had approved, that approval is gone,** and the next Verdict can only be for review first: nobody has approved the new commits. So make that Move only when no other way is left, and never push them before the new Verdict.
- **The network failed,** or GitHub answers with a status of 500 and up: try again twice, a minute apart, and look first each time. Then you are stuck.
- **No commit can fix it:** no access or no credentials, a workflow file that the token may not change, a lease that is out of date. Say that you are stuck. That keeps the approval.
