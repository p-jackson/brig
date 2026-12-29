# Workers run in sbx clone mode

A **Worker**'s **Sandbox** is created in sbx's clone mode, where the **Worker** works on a private clone inside the **Sandbox** and nothing it writes reaches the host. sbx's default is the opposite, a direct mount that shares the working directory with the host, and it is what the **Operator** uses for their own sandboxes. We chose clone mode because a **Worker** is untrusted, and a direct mount would put a `.git` directory it can write on the **Operator**'s machine: git runs the commands named in a repository's config and hooks, so the next git command in that directory, from the **Operator**, a shell prompt, an editor or the **Coordinator**, could run a program of the **Worker**'s choosing outside the **Sandbox**.

## Considered Options

- **Direct mount into a directory Brig creates for each Worker.** The **Operator** could watch uncommitted files change on the host, commits would be readable without the **Sandbox** running, and work would survive removing the **Sandbox**. It is safe only if nothing on the host ever runs git in that directory, a rule that depends on the **Operator** never slipping.

## Consequences

- The host sees a **Worker**'s commits only. The **Coordinator** fetches them from the **Sandbox** into the **Repository**'s registered checkout each time a **Stage** move reports one, which works only while the **Sandbox** is running.
- The **Operator** reads a **Change** in a worktree that **Brig** creates from the fetched commits, beside the **Repository**'s registered checkout. Uncommitted work is visible only from inside the **Sandbox**: a shell in it, or the **Worker**'s pane.
- Anything not fetched or pushed is lost when the **Sandbox** is removed.
- Clone mode mounts the whole source directory into the **Sandbox** read-only, ignored files included, so a **Sandbox** is created from a clean checkout registered for the purpose and never from the **Operator**'s working directory.
