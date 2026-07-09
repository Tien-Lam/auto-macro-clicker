# Adversarial Review

An adversarial review is a clean-context Codex review that challenges the implementation approach, design choices, tradeoffs, assumptions, and real-world failure modes. It is not just a stricter bug hunt.

The review is read-only. The reviewing agent must not edit files, apply patches, or plan fixes.

## When To Run

Run this before marking work Done when a change:

- Changes native recording, playback, target focus, global hotkeys, or gamepad triggers.
- Changes persistence schema or migration behavior.
- Changes security, permissions, packaging, or release behavior.
- Introduces a broad architectural decision.
- Prepares a release candidate.

## Scope Selection

Use one of these scopes:

- Working tree: review uncommitted changes.
- Branch: review `main...HEAD`.
- Base ref: review `<base>...HEAD`.

If the scoped change is tiny, the review can run in the foreground. For anything larger or unclear, run it in the background.

Argument handling for the local Codex command:

- `--scope working-tree`: review `git status --short --untracked-files=all`, `git diff --cached`, `git diff`, and the full contents of untracked files that are part of the intended change.
- `--scope branch`: review `git diff main...HEAD`.
- `--base <ref>`: review `git diff <ref>...HEAD`.
- Additional trailing text is passed through as the review focus.

## Codex Prompt

Use a separate clean-context Codex agent. Do not fork the current conversation context unless the review explicitly needs prior discussion; pass only the repo path, scope, and focus.

```text
You are performing an adversarial, read-only review of the Auto Macro Clicker repository.

Repository: V:\Projects\auto-macro-clicker
Scope: <working tree | main...HEAD | base...HEAD>
Focus: <optional focus>

Core constraints:
- Review only. Do not edit files or suggest that you are about to make changes.
- Challenge the implementation approach, design choices, tradeoffs, assumptions, and failure modes.
- Prioritize risks that could break real users, corrupt macro data, send unintended input, hide failure states, or make testing/review gates misleading.
- Include concrete file/line references where possible.
- Lead with findings ordered by severity.
- If you find no issues, say so clearly and list residual risks or test gaps.
```

## Expected Output

The review should return:

- Findings ordered by severity.
- Open questions or assumptions.
- Test gaps and release risks.
- A short verdict: approve, approve with follow-up, or block.

## Recording Results

Attach or summarize the adversarial review in the linked PR and Linear issue. A blocking adversarial review keeps the Linear issue out of Done.
