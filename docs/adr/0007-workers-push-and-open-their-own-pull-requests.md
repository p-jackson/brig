# Workers push and open their own pull requests

A **Worker** pushes its branches and opens its pull requests itself, with a GitHub token set on its **Sandbox**. The **Host side** never pushes. We chose this because sbx already carries GitHub credentials into a **Sandbox**, the **Worker** has just run the repository's verification, and the repository's git hooks run where the **Worker** is: a push from the **Host side** would run pre-push hooks on the **Operator**'s machine in a checkout holding **Worker**-written code. The price is that a **Verdict** of "Operator reviews first" is not enforced against a **Worker** that ignores it. A steered **Worker** can push and open a pull request at any time.

## Considered Options

- **The Host side pushes and opens**, and a **Worker** holds only a read-only token. Nothing would reach GitHub except through a **Verdict** or the **Operator**'s approval, and approval would cover exactly the commits the **Operator** read. Dropped because the **Coordinator** would take on git pushes and GitHub calls, run or skip the repository's hooks on the host, and need its own credential handling beside what sbx already does.
- **A write token lent to the Worker at release** and removed afterwards. It keeps the **Worker** opening, but adds the credential handling the **Operator** wanted to avoid, and while the **Worker** holds the token it can still push anything.

## Consequences

- The token's scope is the only control on what a steered **Worker** can reach, so each **Repository** has its own fine-grained token, limited to that **Repository** and without permission to change workflow files, and a **Worker** is given only the token of the **Repository** it was made for. One token for everything was considered and dropped: a **Worker** made for one **Repository** could then push to every other. The full token from `gh auth token` reaches every repository the **Operator** can and is a fallback only.
- The **Coordinator** still refuses a **Verdict** of "open the pull request" for causes it can see (a high **Risk Level**, a **Sensitive Area**, a changed path that matches a rule, a **Task** sent back before). That catches a **Worker** that misjudges, not one that ignores the **Coordinator**.
- Approve on the board tells a waiting **Worker** to open its pull requests. It guards against a steered **Lead**, as before, and not against a steered **Worker**.
- The **Coordinator** makes no calls to GitHub. A pull request a **Worker** reports is that **Worker**'s claim, checked for shape only.
- What protects the **Operator** is that nothing merges without them.
