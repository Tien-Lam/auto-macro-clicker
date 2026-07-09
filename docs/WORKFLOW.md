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
- Local gate: run `bun run lint`, `bun run web:build`, and `cargo test --manifest-path src-tauri/Cargo.toml`.
- Manual gate: for native input changes, run the Windows acceptance checklist in Linear issue TIE-11.

## GitHub Flow

- Keep `main` releasable.
- Use short-lived branches named from the Linear issue where possible, for example `tien/tie-11-run-manual-windows-acceptance-pass`.
- Open PRs for review work.
- PRs should link the Linear issue and include validation results.

## Links

- Linear project: https://linear.app/tienlam/project/auto-macro-clicker-c5cc02d857d6
- GitHub repository: https://github.com/Tien-Lam/auto-macro-clicker
