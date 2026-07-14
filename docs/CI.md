# Continuous Integration

## Required status

`Required CI` is the single stable status intended for branch protection. It succeeds only when all blocking jobs pass:

- `Frontend`: TypeScript and PowerShell lint, frontend bundle, TypeScript unit tests, and browser E2E tests.
- `Rust MSRV`: the locked dependency graph and all targets on Rust 1.88.0.
- `Rust lint and tests`: pinned Clippy plus Rust library and integration tests.

The Windows installer smoke remains a separate release/tag workflow because packaging and disposable-install evidence do not need to block every product pull request.

## Hosted baseline

Three successful Windows runs sampled on 2026-07-14 took 15:17, 16:03, and 15:21 wall-clock time (average 15:34). They ran every check serially in one job. The dominant steps were:

| Step | Observed range |
| --- | ---: |
| Rust MSRV check | 3:44–4:06 |
| Clippy | 3:46–4:27 |
| Rust unit tests | 4:04–4:26 |
| Setup and dependency install | 0:55–1:03 |
| Browser E2E | 1:01–1:09 |

The serial Rust phases formed the critical path. TypeScript compilation also ran once during lint and again as part of the frontend build, Playwright downloaded Chromium on every run, and no Rust build cache was restored between hosted runs.

## Optimization strategy

The workflow shortens the critical path by running frontend, MSRV, and pinned Rust validation in parallel. It restores separate Rust caches for incompatible toolchain workloads, caches Bun downloads and Playwright Chromium, bundles the frontend without repeating TypeScript compilation, and runs Rust unit/integration targets in one Cargo invocation.

The stable merge gate preserves the same blocking coverage. Hosted timing after this workflow lands is the authoritative measurement of the improvement; runner queue time should be reported separately from job execution time.
