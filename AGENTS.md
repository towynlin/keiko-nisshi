# Agent notes

- Be brief everywhere: replies, commits, PR bodies, docs.
- No AI model names or IDs in anything committed.
- Before committing, run `scripts/check.sh` and commit only if it passes. It runs the CI checks except the release build.
- Read more only when the task needs it. Start from `docs/index.md`: design, ADRs, plans, and playbooks for deploying, cloud sessions, and delegating to subagents.
- Working from an issue: read it with `gh issue view N --comments`. Specs get amended in comments.
- Docs edits: `docs/` is an OKF v0.3 bundle. Give every concept a `type:`, list it in its directory's `index.md`, and add a line to `docs/log.md`.
