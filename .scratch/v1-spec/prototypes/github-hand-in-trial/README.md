# GitHub hand-in trial

Throwaway files from [GitHub hand-in trial](../../issues/23-github-hand-in-trial.md). The findings are in that ticket's answer.

- `seed/`: what the throwaway repository `p-jackson/brig-gh-trial` was seeded with.
- `listener.py`: stand-in for the Coordinator on a Stage move. A request from inside the Sandbox names a commit and the listener fetches it into a hidden ref while the request is held.
- `mkchain.sh`: makes chained branches inside the Sandbox's clone.
- `pre-push`: the hook installed in the clone.
- `lifetime.sh`: fetches from the Sandbox at given minute marks with nothing else touching it.

The rest was run by hand with `sbx exec`; the commands are quoted in the answer where they matter.
