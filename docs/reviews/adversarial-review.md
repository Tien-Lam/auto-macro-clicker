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

Summarize actionable results in the linked PR and Linear issue. A real blocking finding keeps the issue out of Done until fixed or disproven.
