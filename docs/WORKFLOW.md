# Development Workflow

This repository documents code review, testing, and release mechanics. Product planning and status tracking live outside the source tree.

## Validation gates

- Automated gate: CI must pass on GitHub.
- Local gate: run `bun run lint`, `bun run web:build`, and the relevant test tier from [Testing Strategy](TESTING.md).
- Unit gate: `bun run test:unit` and Rust library tests for pure logic.
- Integration gate: `bun run test:integration` for Rust data-contract smoke coverage, including recording-session event payloads; command-state policy is covered by Rust unit contracts and browser-mock E2E flows.
- Browser E2E gate: `bun run test:e2e` for browser-level workflows with mocked Tauri IPC; this is not a Tauri/native input E2E substitute.
- Manual native-input gate: run [Native Input Acceptance](native-input-acceptance.md) when a change or release requires live-desktop evidence.
- Installer gate: for packaging changes or release candidates, run the hosted installer smoke and record [Windows Installer Acceptance](windows-installer-acceptance.md). It is not a routine product-PR gate.
- Adversarial review gate: run [Adversarial Review](reviews/adversarial-review.md) from a separate clean-context Codex agent for broad, native-input, security-sensitive, or release-candidate changes.

## GitHub Flow

- Keep `main` releasable.
- `main` is not currently protected server-side because this private repository's active GitHub plan does not expose branch protection or repository rulesets. Follow [Branch Protection](BRANCH_PROTECTION.md) until enforcement is available.
- Use short-lived, descriptive branches.
- Open PRs for review work.
- PRs should describe the change and include validation results.
- PRs should include unit/integration/e2e results where relevant.
- PRs that require adversarial review should link or quote the clean-context review result.

## Links

- GitHub repository: https://github.com/Tien-Lam/auto-macro-clicker
- Branch protection: [BRANCH_PROTECTION.md](BRANCH_PROTECTION.md)
