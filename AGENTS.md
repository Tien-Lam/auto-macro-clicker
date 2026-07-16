# Repository guidance

These instructions apply to the whole repository.

## Product and safety boundaries

Auto Macro Clicker is a Windows-first Tauri 2 desktop app. The React renderer configures macros; Rust owns persistence, native recording, playback, triggers, and lifecycle safety.

Treat native input and stored macro data as safety-critical:

- Keep `Ctrl+Alt+Esc` reserved for emergency stop.
- Never claim or implement background input injection. A selected target must be revalidated and focused immediately before input is dispatched.
- Preserve durable target identity checks; a recycled HWND or PID must not redirect input.
- Cancellation and shutdown must release synthetic held keys and mouse buttons before completing.
- Recording and playback must remain mutually exclusive, and stale commands/events must not restart work after an emergency stop.
- Reject unknown imported behavior instead of coercing it. Preserve unsupported stored entries without loading or rewriting them as current data.

See [the macro schema](docs/macro-schema.md) for compatibility rules and [native input acceptance](docs/native-input-acceptance.md) for live-desktop checks.

## Repository map

- `src/`: React renderer. `App.tsx` coordinates UI state; `ipc.ts` is the Tauri boundary; `ipc.mock.ts` supports browser tests; `macro-utils.ts` contains pure helpers; `styles.css` owns shared tokens and layout.
- `src-tauri/src/`: Rust application. `lib.rs` exposes commands and lifecycle policy, `model.rs` defines contracts, `storage.rs` persists macros, `playback.rs` schedules replay, and `platform.rs`/`windows_impl.rs` isolate native behavior.
- `tests/unit/`: TypeScript policy and helper tests.
- `tests/e2e/`: Playwright workflows against mocked Tauri IPC, including accessibility.
- `src-tauri/tests/`: Rust contract tests and the opt-in interactive Windows harness.
- `scripts/`: PowerShell lint and installer-smoke tooling.

Keep Rust models, renderer types, IPC wrappers, the browser mock, and contract tests synchronized when a command or payload changes. Do not hand-edit generated output in `dist/`, `test-results/`, `src-tauri/gen/`, or Cargo target directories.

## Development workflow

Use Bun for JavaScript dependency and script execution. Keep `main` releasable, work on a short-lived branch, and use a pull request for implementation changes. Treat the `Required CI` job as the merge gate whether or not GitHub is currently able to enforce it server-side.

Common commands:

```powershell
bun install --frozen-lockfile
bun run dev
bun run lint
bun run check:msrv
bun run web:build
bun run test:unit
bun run test:integration
bun run test:e2e
```

Run the smallest relevant checks while iterating, then all affected tiers before handoff. Changes to native input, targeting, triggers, cancellation, or shutdown also require the opt-in harness and/or manual checklist when an interactive Windows desktop is available. Packaging and release work follows [Windows distribution](docs/WINDOWS_DISTRIBUTION.md). Full test boundaries are in [the testing guide](docs/TESTING.md).

For broad architectural, native-input, persistence, security-sensitive, or release-candidate changes, use the read-only [adversarial review runbook](docs/reviews/adversarial-review.md) and resolve or disprove credible blocking findings before merge.

## UI conventions

Keep the three-pane desktop workbench: library, timeline, and inspector. Reuse semantic variables and shared controls from `src/styles.css`; do not introduce one-off colors when an existing token fits. Light, dark, and OLED themes must preserve the same hierarchy and visible focus/disabled/error states. At the 1040x680 minimum window size, controls may wrap but must not overflow or obscure Record, Run, Stop, or timeline actions.

UI changes must preserve keyboard operation and WCAG 2.2 AA checks. Run `bun run test:a11y` for focused accessibility work and consult [the accessibility guide](docs/ACCESSIBILITY.md) for manual-review boundaries.

## Linear workflow

Linear is the source of truth for product planning, ownership, priority, and delivery status. GitHub is the source of truth for code review, commits, checks, and releases. Do not duplicate a backlog, roadmap, or transient project status in repository documentation.

- For issue-scoped work, use the connected Linear integration to read the issue and its current comments before changing code. Confirm the team/project and use the workspace's actual statuses rather than guessing their names.
- Treat the issue description and acceptance criteria as scope. Record durable scope changes, decisions, and blockers on the issue when the task authorizes Linear updates.
- Include the Linear issue identifier in the branch name and pull request title or body. Link the pull request back to the issue when carrying work through delivery.
- When asked to manage the full issue lifecycle, move it to the workspace's active status when implementation starts, to review when a pull request is ready, and to done only after merge and required validation. Do not change status, priority, assignee, cycle, or scope when the request is code-only.
- If no matching issue exists, do not invent or create one unless asked. Continue with explicitly requested repository work and report the missing linkage.
- Keep internal Linear URLs, project views, backlog tables, and workflow instructions out of the README and other user-facing GitHub documentation.

## Documentation discipline

Repository docs should describe behavior or procedures that remain useful across issues. Prefer tests and code for implementation detail, workflow files for CI truth, and GitHub releases for release history. Update an existing canonical document instead of adding a second checklist or status report.
