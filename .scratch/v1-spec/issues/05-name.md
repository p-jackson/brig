# Name

Type: grilling
Status: resolved

## Question

What is the project called?

"Orchestrator" is the working title, but the Coordinator is a deterministic board that Workers pull from, so nothing really orchestrates. The name also has to work as a short CLI command, and it decides whether "Coordinator" stays as the name of the service or is replaced.

## Answer

The project is called **Brig**.

- **Scope of the name.** One name for the whole system: the repo, the CLI command, the kit and the skill prefix. "Coordinator" stays as the term for the service's role; the name does not replace it.
- **Why this word.** The Operator wanted a name that evokes the sandbox: untrusted Workers held in. Names drawn from the board, the factory or the gate were set aside.
- **Spelling.** "Brig" in prose, `brig` as the command.
- **What it must not mean.** A brig is literally one cell, so the glossary pins it: Brig is the system as a whole, never a single Sandbox and never the Coordinator alone. `GLOSSARY.md` now carries the entry, and "brig" is on the avoid list for Sandbox and for Coordinator.
- **Derived names.** Anything named after the project takes the prefix: `brig-…` for skills, the kit and any second binary; `BRIG_…` for environment variables. The individual names belong to the tickets that own them: [Worker provisioning](10-worker-provisioning.md) decides whether the Worker side is `brig worker …` or a separate `brig-worker`, and [Factory loop](07-factory-loop.md) names the skills.
- **The repo directory.** It stays at `~/dev/orchestrator` until the map is finished. The Operator then renames it to `~/dev/brig` by hand between sessions. Renaming earlier would cut loose the sessions working other tickets and Claude Code's per-project memory, both of which are keyed to the path.
- **Checks made (2026-12-27).** `brig` is not a command on this machine. The crates.io name `brig` is taken, as was every one of the 29 short enclosure words checked, so availability did not separate the candidates; it was agreed to be a nice-to-have, and a published crate can carry a different name from its binary.
- **Constraints the name met.** One lowercase English word, six letters or fewer, not an existing local command, readable as a prefix.
- **No ADR.** Nothing is built yet, so the name is cheap to change.
