# Task model

Type: grilling
Status: resolved

## Question

What is a Task, and what are the rules around it?

- What a project is, and how Tasks and Workers belong to one.
- What a Task carries (description, a reference to a Ticket, anything else).
- How dependencies between Tasks work, and what "blocked" means for claiming.
- What a claim is, how many Tasks a Worker may hold, and how a claim ends.
- What happens to a Task when its Worker dies or its Sandbox is removed mid-way.
- Who may create, edit and cancel Tasks.

## Answer

Settled with the Operator over five rounds. Terms added to `GLOSSARY.md`: Project, Repository, Task Kind, Attachment. ADR: [a Task completes when its pull request opens](../../../docs/adr/0001-task-completes-when-pr-opens.md).

### Structure

- **Project.** A name that groups Tasks and nothing else: no repository, directory or settings. The host side creates it. One repository may host several Projects.
- **Repository.** Registered with the Coordinator by the host side under a short name. A Worker's Repository is recorded by the host side when the Worker is set up; the Worker never reports it.
- **Task.** Belongs to exactly one Project and carries a title, a description, a Task Kind, a Repository, its dependencies, a priority, an optional Ticket identifier, and its Attachments.
- **Task Kind.** A fixed list, extended only when the Operator wants a new kind. v1 has two:
  - **pull request**: the output is one pull request or a stack of them. Always names a Repository. Ends in a Verdict.
  - **report**: for research and prototyping. The output is a written report handed in as an Attachment, for the Lead to read. No Verdict, no approval step, nothing on GitHub or Linear. May name a Repository or none. If a prototype leaves code behind, the report names the branch; the code is not an output.
- **Attachment.** A text document on a Task, added by the Worker holding the claim or by the host side. Never changed or removed, kept when a claim is released, and never interpreted by the Coordinator. Text only in v1. Plans, review results, reports, and the Operator's feedback are all Attachments.
- **Dependencies.** A Task may depend on other Tasks in the same Project. They may cross Repositories. The Coordinator refuses cycles.

### Who does what

- Only the host side (the Operator, or the Lead through the host CLI) creates, edits, cancels and releases Tasks. A Worker never creates a Task; work it discovers goes in its Verdict reasons or an Attachment.
- Planning is the Lead's work: a skill that plans with the Operator and adds Tasks in bulk. It is not a Task Kind.
- A Task's own fields are editable while it is unclaimed and frozen while it is claimed. It can be cancelled at any time; a Worker learns of a cancel at its next check-in and stops.
- A Worker holds one Task at a time. It asks for the next Task and the Coordinator picks: the highest priority, then the oldest, among claimable Tasks for the Worker's Repository. A report Task with no Repository can go to any Worker. There is no pinning of a Task to a Worker in v1.
- With the Task, the Worker is handed what its dependencies produced: the pull request and branch, or the report.

### Life of a Task

- **Unclaimed.** Blocked while any dependency is not complete; otherwise claimable.
- **Claimed.** A Worker is on it.
- **Waiting for the Operator.** The claim is still held and the Worker waits. Two ways in: a Verdict of "Operator reviews first", or a Worker that cannot carry on (it gives a reason, no Verdict). The Operator's decision is recorded in the Coordinator by the host side:
  - **approve**: the Worker opens the pull request and the Task completes.
  - **send back with feedback**: the same Worker revises and gives a new Verdict. From then on the revised change always returns to the Operator, whatever the new Verdict says.
  - **reject**: the Task is cancelled and nothing leaves the Sandbox.
  - For a stuck Worker the Operator may instead give guidance (the Worker carries on) or release the Task.
- **Complete.** A pull-request Task when its pull request is opened or updated; a report Task when the report is handed in. Completion frees the Worker and unblocks dependents. A complete Task is never reopened.
- **Cancelled.** Tasks depending on it stay blocked until the host side removes the dependency or cancels them.

### Rules that follow

- **No merge tracking.** The Coordinator never learns whether a pull request merged. A Worker whose Task depends on another checks GitHub itself and stacks on the dependency's branch if it has not merged.
- **Follow-up work is a new Task.** GitHub review feedback, or a stack that needs rebasing because the pull request beneath it changed, becomes an ordinary Task that depends on the original, so its Worker is handed the existing pull request and branch and pushes to it. There is no separate follow-up concept.
- **Claims never expire.** Workers check in so a silent one can be shown as silent, but only the host side releases a claim. A released Task returns to the queue with its Attachments kept and is started again from scratch.
- **Only structured values change state.** A Verdict (which recommendation, plus reasons) and the Operator's decisions are fixed values the Coordinator acts on. A Task collects more than one Verdict if it is sent back.

### Considered and dropped

- A Project as one repository: the Operator runs several Projects in one repository, and some Tasks need none.
- Free-text description of what a Task produces: replaced by the fixed list of Task Kinds.
- Sending the same Task back to the queue for each round of GitHub feedback: the Operator preferred a new Task per round and a Task that is done once its pull request is open.
- Any Verdict unblocking dependents: a "review first" Verdict leaves the Task incomplete, so it unblocks nothing.
- The Worker choosing its Task: stacking only needs the Worker to be told its dependencies' state, which the Coordinator can do for the Task it picks.
- Leases that expire: a claim can last hours while a Worker waits on the Operator, so an expiry could hand one Task to two Workers.
- Cross-Project dependencies: not for now.

### Passed to other tickets

- **Trust boundary and Worker auth**: Attachments are untrusted text read by the trusted Lead and by later Workers; it must settle exactly what a Worker may read.
- **Factory loop**: which Attachments each stage requires, and what the loop looks like for a report Task.
- **Getting work out**: how the Operator's decision reaches a waiting Worker.
- **The host CLI and the Lead's skills** (map, not yet specified): the planning skill, bulk Task creation, and the release and decision commands.

## Comments

- **From [Worker provisioning](10-worker-provisioning.md).** A Worker may be made with no Repository; it is handed only report Tasks that name none. A Repository whose `origin` is not on `github.com` takes report Tasks only in v1, and the Coordinator refuses a pull-request Task for it when the Task is added.

## Comments

- **From [Getting work out](09-getting-work-out.md).** A report Task still never opens a pull request, but "nothing on GitHub" is amended: its Worker pushes a prototype branch to `origin` when, and only when, the Task's description asks for one. By default a report may name one commit, which the Coordinator fetches and keeps on the host until the host side deletes it. Approve now means "the Worker opens the pull requests for the commits the Verdict named", and a fresh session in the same Sandbox picks up a Task its Worker still holds.
- **From [Sandbox reuse](16-sandbox-reuse.md).** A released Task may be handed back to the Worker that held it: it restarts in a new Session with an empty context and a reset clone. A Task with two or more unmerged dependencies in its Repository that are not built one on the other leaves its Worker stuck; the Coordinator cannot hold the Task back because it tracks no merges, so `brig task add` warns about the shape instead.
- **From [Board](11-board.md).** The Operator can also create a Task on the board, from a Follow-up. Creating Tasks is still the host side's alone.
- **From [Coordinator interface: host half](32-coordinator-interface-host-half.md).** A Project is created by its own call and can be renamed; a Task for an unknown Project is refused. Priority is low, normal or high. A Task's id is one global number. Every host-written field of an unclaimed Task can be edited except its Project and Task Kind, and a claimed Task is frozen until released. A Task's state is one of blocked, ready, claimed, waiting for review, complete or cancelled; stuck is a mark on a claimed Task, not a state. A release wipes the "sent back before" mark with the rest of the Claim. Cancel and reject take an optional short reason. Nothing is deleted from the record.
