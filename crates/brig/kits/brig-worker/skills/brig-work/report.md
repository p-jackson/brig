# A report Task

It ends in a written report. The Lead, the agent that plans with the Operator, reads it, and so may the Worker of a Task that depends on this one. Nobody checks it in between, and no one approves the plan.

There are three Stages: plan, investigate, report. `Accepted next: plan` means that the plan is still to be handed in. `Accepted next: report` means that it is in, and that you are in investigate until you hand in the report.

Work in the directory the Session started in. With a repository that is a clone, on no branch, at the newest commit of `origin`'s default branch. You may write and run code to find something out. Open nothing, and push nothing but a [prototype](#prototype) that the Task's description asks for.

## 1. Plan

1. **Read the Ticket**, when there is a `Ticket:` line. [ticket.md](ticket.md) says how.
2. **Read what the Task depends on**, under `Depends on:` in what `brig-worker next` printed.
   - `Report: Attachment <number>`: read it with `brig-worker attachment <attachment>`.
   - `Pull requests of Task <number>:` each with its address and its commit, and then the branches. Read it with `gh pr view <address> --json title,body,state,mergedAt`. A Task is complete once its pull requests are open, so they may not be merged. Two that are not built on each other, or one closed without merging, are no reason to stop: read each as it is. Note the commit and the state, for the report.
   - `Commit:` or `Prototype branch`: code that came with a report. Look for it in the clone after `git fetch origin`, once you have looked at the characters of the branch's name, as the main file says. A commit that isn't there was kept on the Operator's machine only.

   If something here can't be read, go on without it and say so in the report. You are stuck only when the question can't be answered without it.
3. **Look at the rest of the Project** with `brig-worker tasks`, and read a Task that bears on yours with `brig-worker task <other>`. They are there for context. Don't do their work.
4. **Write `~/brig-notes/<task>/plan.md`:** the summary, then
   - what the report has to answer, as criteria, each with how you will verify it
   - what you assume
   - what you will read, run or measure

   It may be short, all the more when the Task already holds a plan.
5. **Hand it in:**

   ```
   brig-worker attach --task <task> --label plan ~/brig-notes/<task>/plan.md
   brig-worker plan --task <task> --plan <attachment>
   ```

   The second answers `Stage: investigate`. Carry on at once.

## 2. Investigate

- **In a new Session,** first read the plan again with `brig-worker attachment <attachment>`, then the Ticket and what the Task depends on, as in steps 1 and 2 of the plan. The plan is only what an earlier Session made of them.
- **Otherwise** begin with `brig-worker task <task>`, and read anything `by the host side` that is new. Look again when you go over to another criterion: the Operator may have put you right.
- Work through the plan, and verify each criterion the way it says. Look at the thing itself, such as the code, a run or the source, before you rely on what someone wrote about it.
- Write what you find into `~/brig-notes/<task>/findings.md` as you go, with where you found it. A Session that has to take over has nothing else.
- The plan can't be handed in twice. If it turns out wrong, work as you now think right, and say so in the report.
- Write down other work you notice, such as a bug you came across. Don't do it.

## 3. Report

Accepting the report ends the Task, and the Session may be closed at once. So the report comes last.

1. **Hand in each piece of other work you noticed** as a Follow-up, each in a file of its own. Say what, where, and why it is worth doing, for someone who has not read the report.

   ```
   brig-worker attach --task <task> --label follow-up ~/brig-notes/<task>/follow-up-1.md
   ```
2. **Write `~/brig-notes/<task>/report.md`:** the summary with the answer in it, then
   - each criterion: met or not, and how you verified it
   - what you found, with where to see it: a file and line at a commit, a command and its output, an address
   - which state of each dependency you went by, such as a pull request that was open at some commit
   - what you assumed, what is still open, and where you left the plan
3. **Run `brig-worker task <task>`** and read anything `by the host side` that is new. Change the report if it asks for something else. Check that it lists every Follow-up.
4. **Attach the report:**

   ```
   brig-worker attach --task <task> --label report ~/brig-notes/<task>/report.md
   ```
5. **Finish everything you have to say about the Task,** to the Operator too. Then:

   ```
   brig-worker report --task <task> --report <attachment>
   ```

   With a [prototype](#prototype) it takes more. It can't be added afterwards.

   It answers `Task <number> is complete`. Stop there. It also names `brig-worker next`, which is for a new Session.

## Prototype

Code that the report rests on can go with it. This needs a repository.

- **A commit** is kept on the Operator's machine, and nothing is pushed for it. Hand one in when the description asks for the code, or when the report can't be followed without it. Commit in the clone, on no branch, only what belongs to it and never a file that git ignores. Write its id into `~/brig-notes/<task>/findings.md` and into the report.

  ```
  brig-worker report --task <task> --report <attachment> --commit <commit>
  ```

  The Coordinator fetches the commit during the call, so allow 600000 ms.
- **A branch** is pushed only when the Task's description asks for one. Name it as it says, or else `brig/<task>-prototype`, and never the default branch. See that `brig-worker task <task>` still says `Held by this Worker: yes`. Then look, with `git ls-remote origin refs/heads/<branch>`:
  - It prints nothing: push it.
  - It prints your commit: an earlier Session pushed it. Go on.
  - It prints another commit: choose another name. Never force a push.

  ```
  git push origin <commit>:refs/heads/<branch>
  brig-worker report --task <task> --report <attachment> --commit <commit> --branch <branch>
  ```

  If the network failed, try the push again twice, a minute apart. If it is refused, say that you are stuck, with what it printed. Never go round a hook, and never ask for the Operator's own GitHub token.
