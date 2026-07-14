# Development Workflow

This project tracks product work in Linear and code review/testing in GitHub.

## Linear Flow

- Backlog: valid work that is not committed for the current pass.
- Todo: committed work that is ready to pick up.
- In Progress: implementation is actively changing code or product decisions.
- In Review: implementation is complete and the linked GitHub branch or PR is ready for review.
- Done: review is complete and required validation has passed.

The Linear workspace does not currently expose a separate Testing issue status. Testing is treated as a required gate between In Progress and In Review or Done:

- Automated gate: CI must pass on GitHub.
- Local gate: run `bun run lint`, `bun run web:build`, and the relevant test tier from [Testing Strategy](TESTING.md).
- Unit gate: `bun run test:unit` and Rust library tests for pure logic.
- Integration gate: `bun run test:integration` for Rust data-contract smoke coverage, including recording-session event payloads; command-state policy is covered by Rust unit contracts and browser-mock E2E flows.
- Browser E2E gate: `bun run test:e2e` for browser-level workflows with mocked Tauri IPC; this is not a Tauri/native input E2E substitute.
- Manual native-input gate: run [Native Input Acceptance](native-input-acceptance.md) when the linked issue or release scope requires live-desktop evidence. The full V1 desktop pass is explicitly deferred to TIE-11 in v1.1; V1 relies on the opt-in native harness and does not claim that manual checklist passed.
- Installer gate: for packaging changes or release candidates, run the hosted installer smoke and record [Windows Installer Acceptance](windows-installer-acceptance.md). It is not a routine product-PR gate.
- Adversarial review gate: run [Adversarial Review](reviews/adversarial-review.md) from a separate clean-context Codex agent for broad, native-input, security-sensitive, or release-candidate changes.

## GitHub Flow

- Keep `main` releasable.
- `main` is not currently protected server-side because this private repository's active GitHub plan does not expose branch protection or repository rulesets. Follow the interim gates in [Protected Main Plan](PROTECTED_MAIN_PLAN.md) until TIE-21 can enforce them in GitHub.
- Use short-lived branches named from the Linear issue where possible, for example `tien/tie-11-run-manual-windows-acceptance-pass`.
- Open PRs for review work.
- PRs should link the Linear issue and include validation results.
- PRs should include unit/integration/e2e results where relevant.
- PRs that require adversarial review should link or quote the clean-context review result.
- Do not mark TIE-21 Done until GitHub is actually enforcing required PRs and the `Bun, TypeScript, Rust` check on `main`.

## Links

- Linear project: https://linear.app/tienlam/project/auto-macro-clicker-c5cc02d857d6
- GitHub repository: https://github.com/Tien-Lam/auto-macro-clicker
- Protected main plan: [PROTECTED_MAIN_PLAN.md](PROTECTED_MAIN_PLAN.md)
