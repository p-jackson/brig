# A Task completes when its pull request opens

A pull-request **Task** is complete as soon as its pull request is opened or updated, not when it merges, and the **Coordinator** never tracks merges. We chose this so a **Worker** is free the moment its change is out, and so a dependent **Task** can start straight away: its **Worker** is handed the dependency's pull request and branch, checks GitHub itself, and stacks on the branch if it has not merged.

## Considered Options

- **Complete on merge, recorded by the host side.** Dependents would always start from merged code, but nothing could start until the **Operator** had merged, and either the **Worker** stays tied up or the **Coordinator** needs a way to learn about merges.
- **Send the same Task back for each round of review feedback.** One **Task** per change with a history of attempts. Dropped in favour of a **Task** that is finished once its pull request is open.

## Consequences

- Work that follows an open pull request (review feedback from GitHub, rebasing a stack after the pull request beneath it changed) is a new, ordinary **Task** that depends on the original. A complete **Task** is never reopened.
- The board cannot show whether a change has merged from the **Coordinator**'s own state.
- A **Worker** that finds its dependency's pull request closed without merging cannot carry on and puts its **Task** in the waiting state for the **Operator**.
