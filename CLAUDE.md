# vr-ide

- No AI attribution: commit messages and PR descriptions carry no `Co-Authored-By: Claude` trailer, no "Generated with Claude Code" line and no 🤖.
- vr-ide code is the primary decision maker: every decision code can make deterministically (switching accounts, clearing context, choosing the next task, retrying, merging when checks pass, picking defaults) is made by vr-ide code, not left to the model or the user. The model is asked only for what code cannot decide (understanding text, writing code, judging a design); vr-ide validates its answer and acts on it itself. A design that relies on the model to remember, notice or choose something code could do is a review finding.
- Away mode (answering or refusing prompts while the user is away) belongs to the ai-dev-team plugin, not to vr-ide; vr-ide only offers the shortcuts that type the plugin's `/hangs-up` and `/iam-back` commands.
