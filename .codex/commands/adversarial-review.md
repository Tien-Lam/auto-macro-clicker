---
description: Run a clean-context Codex adversarial review
argument-hint: "[--wait|--background] [--base <ref>] [--scope working-tree|branch] [focus ...]"
---

Run a clean-context Codex subagent review that challenges the implementation approach, design choices, tradeoffs, assumptions, and real-world failure modes.

This command is review-only:

- Do not fix issues.
- Do not apply patches.
- Do not suggest that changes are about to be made.
- Return the review output to the user.

Default behavior:

- Use a separate clean-context agent.
- `--scope working-tree`: review `git status --short --untracked-files=all`, `git diff --cached`, `git diff`, and the full contents of untracked files that are part of the intended change.
- `--scope branch`: review `git diff main...HEAD`.
- `--base <ref>`: review `git diff <ref>...HEAD`.
- Additional trailing text is passed through as the review focus.
- Prefer background for broad changes.

Prompt template and expectations are documented in `docs/reviews/adversarial-review.md`.
