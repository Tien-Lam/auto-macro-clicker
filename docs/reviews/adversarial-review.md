# Adversarial Review

Run a read-only review from a separate clean-context Codex agent before merging native-input, persistence, security-sensitive, broad architectural, or release-candidate changes.

Spawn one new agent without forking the implementation conversation. Give it only the repository path, the diff scope (`working tree`, `main...HEAD`, or another base), and an optional focus.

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

The agent should return findings ordered by severity, test gaps, and a short verdict. Do not create work for purely theoretical concerns with no credible user impact; record deferred observations without turning each one into a blocking issue.

Summarize actionable results in the pull request. A real blocking finding must be fixed or disproven before merge.

## Failures to look for on a Mac

Give these to the reviewer for changes to Mac recording, playback, targeting or release:

- A recycled window ID, a recycled process ID, or a relaunched process at the same path is accepted as the chosen window.
- The right app but the wrong window has focus, or focus changes after the check and before the input.
- A sheet, menu, overlay or another window covers the point, or the user moves the mouse before the click.
- A changed screen arrangement or scale redirects a click.
- A permission is lost while a key or button is held.
- The emergency stop is not registered, but Record or Run stays on.
- A start that was queued before the emergency stop runs after it.
- A recording includes replayed input or the Stop control, or has a gap that is not reported.
- Windows data is loaded as Mac data, or unknown data is dropped, changed or activated.
- A new signature loses a permission, and the app carries on partly working.
- Closing the window, quitting, sleep or logout skips the release of held input, or a release is refused because focus or permission changed.
