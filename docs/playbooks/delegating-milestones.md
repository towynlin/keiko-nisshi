---
type: Playbook
title: Delegating a milestone to subagents
description: How M1 was planned, split into issues, and implemented by parallel subagents, and what to do differently.
tags: [agents, planning, github]
generated: { by: "agent:claude-code", at: "2026-12-16T08:16:00Z" }
---

# Delegating a milestone to subagents

## Plan

- Write `docs/plans/<milestone>.md` (scope, decisions, task table with dependencies, exit criteria). Ask the user the decisions that change the work before writing it.
- Create a GitHub milestone and one issue per PR. Issues are self-contained specs that state what they depend on.
- Group the issues into waves by dependency. The user merges between waves; agents never merge.

## Brief each agent

- Start each agent in its own worktree, on a `claude/*` branch from `origin/main`.
- Tell it what is already merged that it builds on: names, signatures, helpers. Ask it to report its public API back, then pass that on to the next wave.
- Read issues with `gh issue view N --comments`: specs get amended in comments when an earlier PR changes an interface (M1: the write URL became a path param).
- Before reporting, the agent waits for CI on its head commit and fixes what it broke. CodeQL runs weekly, not on PRs, so its alerts show up after merge.

## Parallel PRs

- When two PRs will touch the same new module, name its file and signatures in both prompts (M1: `src/web/layout.rs`).
- Check that dependency versions agree across open PRs. M1 briefly had jiff 0.2 and 1.1.
- The PR merged second reconciles: merge `origin/main` (no rebase, no force-push) and regenerate `Cargo.lock` with `cargo update -w`; don't hand-merge it.

## Deploy-affecting changes

- New required env vars stop startup until set. Collect them in one user-facing issue as they land (M1: #20). `repo-checks` fails if one is missing from the server README.

## GitHub CLI and CodeQL

- `gh issue view`, `gh pr create` and `gh pr edit` can fail with the classic-projects GraphQL deprecation error. Use `--json` fields or `gh api` (REST).
- Run `gh` from inside the repo, or pass `-R owner/repo`.
- CodeQL `rust/hard-coded-cryptographic-value` flags constant keys even in tests. Generate test keys at runtime (`getrandom`, `LazyLock`).

## Afterwards

- Remove merged worktrees and their local branches once each branch is pushed and its PR merged.
