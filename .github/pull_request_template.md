## Summary

- 

## Validation

- [ ] `bun run lint` (TypeScript and pinned Rust Clippy)
- [ ] `bun run check:msrv` (locked graph on declared Rust toolchain)
- [ ] `bun run web:build`
- [ ] `bun run test:unit`
- [ ] `bun run test:integration` data-contract smoke tests
- [ ] `bun run test:e2e` browser E2E tests with mocked Tauri IPC
- [ ] `cargo test --manifest-path src-tauri/Cargo.toml`
- [ ] Native input acceptance, when the change touches recording, playback, targets, hotkeys, gamepads, or stop behavior
- [ ] Clean-context adversarial review, when the change is broad, native-input, security-sensitive, or release-candidate work
- [ ] Runtime-state race coverage, when the change touches playback, recording, triggers, emergency stop, or startup hydration
- [ ] Disposable-profile installer smoke evidence, when the change touches packaging, signing, or release behavior

## Linear

- Issue:
- Status before merge: implementation complete, relevant tests passing, review/adversarial review complete
