# Security

## Reporting a vulnerability

Please report it privately, through GitHub: open the repository's [Security tab](https://github.com/p-jackson/brig/security) and choose **Report a vulnerability**. Only the maintainer can read the report. Please don't open a public issue or pull request for it.

It helps to say which commit you looked at, what an attacker needs to begin with, what they gain, and how to reproduce it.

Brig is one person's project, so there is no promised response time and no bounty.

## What is covered

Brig has no releases yet. Only the newest commit on `main` is supported.

Brig assumes that the agent in the sandbox may misbehave. A way for an agent to do any of these is a vulnerability:

- change or read a task it isn't allowed to
- pass itself off as another agent, or as you
- approve its own work
- reach your files, or run something on your machine, through Brig
- put something on Brig's web page that runs as code

The README's [stated limits](README.md#what-it-does-and-doesnt-protect-you-from) are known and are not vulnerabilities in Brig. Report a hole in Docker's sandbox to [Docker](https://www.docker.com/trust/vulnerability-disclosure-policy/), and one in Claude Code to [Anthropic](https://www.anthropic.com/responsible-disclosure-policy).
