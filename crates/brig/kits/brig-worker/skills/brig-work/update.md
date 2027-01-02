# Update a dependency's pull request

Only when the Task's description says so. Building on top is the normal case. What others wrote must all still be there when you are done.

## Plan it

The pull request to update is your first Change. Each one that stands on it and is of a Task that yours depends on is a Change too, in their order, because it has to follow. Find what stands on a branch with:

```
gh pr list --base '<branch>' --state open --json url,headRefName,headRefOid,isCrossRepository
```

Every one keeps its branch, its base on GitHub and its address. Write those into `changes.md`, and as its **start** the commit that its branch has now.

**One that no dependency handed you** you leave alone, with all that stands on it. Name it to the Operator at the end: it is behind now, and **Rebase stack** in GitHub's merge box brings it in line.

You are stuck, and say which pull request it is and what would help, when one of yours

- is not `OPEN`, or is from a fork
- shares its base with another one of yours
- has to be moved, and one that nobody handed you stands on it
- doesn't hold the one below it: `git merge-base --is-ancestor <startbelow> <start>` exits with 1
- has merges of its own: `git rev-list --merges --count <startbelow>..<start>` doesn't print 0

The last two are for those above the first.

## Work on it

[Implement](pull-request.md) says how to make the branch.

- **The one to update** gets new commits on top. Amend and rebase nothing. Its base at the implement Move is its start, so that its diff is what you add. It is pushed without force.
- **Each one above it** is moved onto the new head of the Change below, which is also its base at the implement Move. The old base is the start of the one below, and later the head it was last moved onto:

  ```
  git rebase --onto <newbase> <oldbase> '<branch>'
  ```

  Then [see that nothing is lost](#see-that-nothing-is-lost), and add commits of your own on top if it needs any. It is pushed with a lease, as [open.md](open.md) says.

## See that nothing is lost

After each move, and again right before a push with a lease. `<old>` is the commit that `origin` has for the branch now:

```
git fetch origin
git range-diff <old>...<head>
```

Each line is a commit: the old one on the left, the new one on the right.

| Sign | It means |
|---|---|
| `=` | It is there, unchanged. |
| `>` | It is new. |
| `!` | It was changed on the way. Read both with `git show`. |
| `<` | It is gone. With a `>` of the same title, read both, as for `!`. |

Every line that the author added or took away has to be so in the new one too, or in the Change below, which git calls `patch contents already upstream`. Then name that commit in the evidence. Only the lines around it may differ. What you settled in a conflict by taking one side is where content gets lost.

If something is missing, bring it back, or you are stuck. If you aren't sure, or the command fails, you are stuck. Push nothing then.
