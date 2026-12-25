# Accessibility

The interface targets [WCAG 2.2 Level AA](https://www.w3.org/TR/WCAG22/) as its minimum accessibility baseline.

## Automated Gate

Run the focused accessibility suite with:

```powershell
bun run test:a11y
```

The same tests run automatically inside `bun run test:e2e` and the required frontend CI job. A detected violation fails the command.

The Playwright audit uses axe-core's WCAG 2.0, 2.1, and 2.2 Level A/AA rules across every screen in light, dark, and OLED at the minimum window size, including dialogs, empty content, permission remediation, choosing a window, active recording/playback, cleanup-unverified, and error states.

## Review Boundary

Automated analysis cannot prove complete WCAG conformance. Keyboard operation, focus order and visibility, screen-reader announcements, zoom/reflow, motion, and platform-native behavior still require human review when affected. The automated gate is the minimum regression barrier, not a substitute for that review.

## Manual macOS review checklist

Keep these rows explicitly unverified until they are run in the production WKWebView on a disposable macOS profile:

- [ ] With VoiceOver enabled, traverse Home, a macro page and its side panel, the run strip, the readiness list, dialogs, target recovery, and permission remediation in reading order.
- [ ] Confirm status updates are announced once, errors are assertive without repetition, and focus stays on the initiating control.
- [ ] Complete every editing, import/export, target, advanced-key, Record/Run request, Stop, dialog, and recovery action using only the keyboard.
- [ ] Confirm visible focus is never clipped or obscured in light, dark, and OLED themes.
- [ ] At 1040x680, 200% browser zoom, increased macOS text size, and a representative larger window, confirm Record, Start, Stop, the steps, and disabled reasons remain visible without horizontal overflow.
- [ ] Confirm disabled controls expose their reason to VoiceOver and cleanup-unverified recovery is reachable without a pointer.
- [ ] Confirm reduced-motion settings remove nonessential motion and do not hide state changes.

Record the exact commit, app identity, macOS version/build, CPU architecture, VoiceOver version/settings, viewport/scale, theme, keyboard sequence, outcome, and screenshots or recordings. Automated axe or browser results must not mark these human observations passed.

References:

- [Web Content Accessibility Guidelines (WCAG) 2.2](https://www.w3.org/TR/WCAG22/)
- [Understanding Success Criterion 1.4.11: Non-text Contrast](https://www.w3.org/WAI/WCAG22/Understanding/non-text-contrast)
- [axe-core rules and limitations](https://github.com/dequelabs/axe-core)
