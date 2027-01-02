# Open the pull requests

The Stage is open. You may open pull requests from exactly the commits that the Verdict named, which are the heads in `changes.md` and, after an approval, the ones printed. Nothing else goes out.

A Session may have died at any point here. So each step looks first, and does only what is missing. After `Stuck:` too, begin at step 1.

1. **Look whether the Task is still yours:** `brig-worker task <task>` says `Held by this Worker: yes`. Do it again before step 3. Read anything new `by the host side`.
2. **Push.** Look at every branch of yours:

   ```
   git ls-remote origin refs/heads/<branch>
   ```

   If each is at its commit already, go on. If one is there at a commit that you neither pushed nor started from, say that you are stuck. Otherwise push them all in one command, each commit by its id. The pre-push hook may take a while, so allow 600000 ms.

   ```
   git push --atomic origin <head>:refs/heads/<branch> <head>:refs/heads/<branch>
   ```

   A force-push is only for a branch that a dependency handed you, when its history had to change, and only with a lease on the commit you started from. Never for any other branch:

   ```
   git push --atomic --force-with-lease=refs/heads/<branch>:<start> origin <head>:refs/heads/<branch>
   ```
3. **Open a pull request for each Change,** the lowest first. Look first:

   ```
   gh pr list --head <branch> --state open --json number,url,headRefOid,baseRefName,isDraft,isCrossRepository
   ```

   One that is there, and not from a fork, is the one. If you opened it, put a wrong base right with `gh pr edit <number> --base <base>`. After an approval make a draft of yours ready with `gh pr ready <number>`. Leave the rest of a dependency's pull request as it is. If there is none:

   ```
   gh pr create --draft --base <base> --head <branch> --title '<title>' --body-file ~/brig-notes/<task>/body-<key>.md
   ```

   - **Draft:** after a Verdict to open, which nobody has looked at. After an approval take the word for it out of the command, so that it opens ready for review.
   - **Base:** the branch of the Change below. For the lowest it is the branch the work started from, or the default branch if that one is merged by now. The branch's name, without `origin/`.
   - **Title and body:** write them yourself, the title without a `'` in it, as the repository's pull request template and conventions ask. Name the Ticket so that the tracker picks it up: `Fixes ENG-123` or `Fixes owner/repo#12`, and for a `part of` Ticket `Part of ENG-123` or `Refs owner/repo#12`. In a stack only the top one closes it, and every body says which Changes the Verdict wants read: the ones with `read = true` in `~/brig-notes/<task>/verdict.toml`. Mention nobody with an `@`.
   - Write its address into `changes.md`.
4. **Group a stack,** when the Task has more than one Change. Look first, with the number of the lowest:

   ```
   gh api 'repos/{owner}/{repo}/stacks?pull_request=<number>'
   ```

   If it lists them all, go on. Otherwise give the numbers of all of them, the lowest first, and the base of the lowest. Without that base the lowest would be moved to the default branch.

   ```
   gh stack link --base <base> <first> <second>
   ```

   If `gh stack` is not there, one request does the same:

   ```
   gh api --method POST 'repos/{owner}/{repo}/stacks' --input - <<'END'
   {"pull_requests": [<first>, <second>]}
   END
   ```

   If that fails too, try once more and then leave it: each is on top of the other all the same. Say so to the Operator at the end.
5. **Hand in what is left,** such as a Follow-up. Then say what you have to say to the Operator, in a few lines with the addresses.
6. **Make the Move** with `~/brig-notes/<task>/opened.toml`, a table for each Change:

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

   If it answers `no longer held`, name the pull requests that are open in the line you tell the Operator. Don't close them.

## When opening fails

- **New commits can fix it,** such as what a pre-push hook or a rule of the branch asks for. Never go round a hook. Go back to Implement in [pull-request.md](pull-request.md) with the fix, then checks, and the reviews if the diff changed. The rounds go on from where they were.

  The implement Move ends the Verdict. **If the Operator had approved, that approval is gone,** and the next Verdict can only be for review first: nobody has approved the new commits. So make that Move only when no other way is left, and never push them before the new Verdict. A branch that is on `origin` by now takes only commits on top, because you can't force-push it: bring a Change above up to date with `git merge` and not with a rebase.
- **The network failed,** or GitHub answers with a status of 500 and up: try again twice, a minute apart. Then you are stuck.
- **No commit can fix it:** no access or no credentials, a workflow file that the token may not change, a lease that is out of date, a branch that somebody else moved. Say that you are stuck. That keeps the approval. Once the Operator has answered, begin at step 1.
