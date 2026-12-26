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

- `src/`: React renderer. `App.tsx` picks the screen; `app/workspace.ts` holds everything the app knows and does, without React; the other files in `app/` are the screens and their wording; `ipc.ts` is the Tauri boundary; `ipc.mock.ts` supports browser tests; `macro-utils.ts` contains pure helpers; `styles.css` owns shared tokens and layout.
- `src-tauri/src/`: Rust application. `lib.rs` exposes commands and lifecycle policy, `model.rs` defines contracts, `storage.rs` persists macros, `playback.rs` schedules replay, `detectors/` and `visual.rs` check the screen, and `platform.rs` isolates native behavior in `windows_impl.rs` and `macos_impl.rs`. `macos_recording.rs`, `macos_playback.rs` and `final_candidate.rs` hold the Mac recorder and player, which only the opt-in Mac builds include.
- `tests/unit/`: TypeScript policy and helper tests.
- `tests/e2e/`: Playwright workflows against mocked Tauri IPC, including accessibility.
- `src-tauri/tests/`: Rust contract tests and the opt-in interactive Windows harness.
- `scripts/`: CI job planning, lint, Windows installer smoke, and macOS build and evidence tooling.
- `docs/`: `USER_GUIDE.md` describes the app for the people who use it; the other files are for development, testing and release. `docs/images/` holds the README screenshots, in light and dark.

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

GitHub Actions minutes are limited. Run the affected checks locally before pushing to a pull request, and push finished work once instead of pushing each commit. When jobs fail before their first step, the account has run out of minutes: say so, and do not report the change as having passed CI.

The macOS job runs only on `main`, after a merge. When you merge a change to the renderer, `src-tauri/`, or macOS scripts, check that run and fix a macOS failure before other work.

For broad architectural, native-input, persistence, security-sensitive, or release-candidate changes, use the read-only [adversarial review runbook](docs/reviews/adversarial-review.md) and resolve or disprove credible blocking findings before merge.

## UI conventions

Keep one way through the app: Home lists the macros, and a macro page shows its steps from top to bottom, with one side panel for the selected step, the start keys, or the settings. Changes save by themselves and can be undone, so do not add Save buttons or ask before something that can be brought back. While a macro runs or records, one strip with labelled Pause, Stop, Throw away and Finish buttons stays on every screen. A control that is off must say why, next to it. The editor for Mac macros still has its own layout inside this frame. Write what people read in plain words, and keep shared wording in `src/app/words.ts`. Reuse semantic variables and shared controls from `src/styles.css`; do not introduce one-off colors when an existing token fits. Light, dark, and OLED themes must preserve the same hierarchy and visible focus/disabled/error states. At the 1040x680 minimum window size, controls may wrap but must not overflow or obscure Record, Start, Stop, or the steps.

UI changes must preserve keyboard operation and WCAG 2.2 AA checks. Run `bun run test:a11y` for focused accessibility work and consult [the accessibility guide](docs/ACCESSIBILITY.md) for manual-review boundaries.

## GitHub workflow

GitHub Issues and GitHub Projects own planning, priority, ownership, decisions and delivery status. Follow [the GitHub workflow](docs/GITHUB_WORKFLOW.md). Read the issue and comments before code changes; preserve native sub-issues, blocked-by prerequisites and final manual phases. Include the owning GitHub issue in the branch and PR. Record scope changes, blockers, review and acceptance evidence on that issue. Close as completed only after matching acceptance, required validation and merge. Historical TIE IDs resolve through [the migration index](docs/linear-migration/README.md).

## Documentation discipline

Repository docs should describe behavior or procedures that remain useful across issues. Prefer tests and code for implementation detail, workflow files for CI truth, and GitHub releases for release history. Update an existing canonical document instead of adding a second checklist or status report. When a change alters what people see or can do, update [the user guide](docs/USER_GUIDE.md) in the same pull request, and the README and its screenshots if they no longer match.

## GitHub products and documentation

Use GitHub Issues for scope and acceptance, GitHub Projects for status and priority, GitHub Pull Requests for review, GitHub Actions for automated verification and authorized publishing, and GitHub Releases for versioned releases. Keep README.md, AGENTS.md and repository Markdown docs canonical; an existing GitHub Wiki is a navigation index. Follow [the product map and documentation policy](docs/GITHUB_WORKFLOW.md).
