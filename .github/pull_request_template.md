## Summary

- 

## Validation

- [ ] `bun run lint` (GitHub Actions pins, TypeScript, PowerShell, and pinned Rust Clippy)
- [ ] `bun run check:msrv` (locked graph on declared Rust toolchain)
- [ ] `bun run web:build`
- [ ] `bun run test:unit`
- [ ] `bun run test:integration` data-contract smoke tests
- [ ] `bun run test:e2e` browser E2E tests with mocked Tauri IPC
- [ ] Native input acceptance, when required by the change or release scope
- [ ] Clean-context adversarial review, when the change is broad, native-input, security-sensitive, or release-candidate work
- [ ] Hosted installer smoke and Windows installer acceptance, for packaging changes or a release candidate

## Review evidence

- Relevant tests:
- Adversarial review or manual acceptance evidence, when required:
