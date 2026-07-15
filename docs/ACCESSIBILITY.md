# Accessibility

The interface targets [WCAG 2.2 Level AA](https://www.w3.org/TR/WCAG22/) as its minimum accessibility baseline.

## Automated Gate

Run the focused accessibility suite with:

```powershell
bun run test:a11y
```

The same tests run automatically inside `bun run test:e2e` and the required frontend CI job. A detected violation fails the command.

The Playwright audit uses axe-core's WCAG 2.0, 2.1, and 2.2 Level A/AA rules across representative light, dark, and OLED workspaces, dialogs, empty content, active recording, and persistent error states. A complementary browser check enforces readable native selects and options in dark and OLED modes, including a minimum 4.5:1 text contrast ratio.

## Review Boundary

Automated analysis cannot prove complete WCAG conformance. Keyboard operation, focus order and visibility, screen-reader announcements, zoom/reflow, motion, and platform-native behavior still require human review when affected. The automated gate is the minimum regression barrier, not a substitute for that review.

References:

- [Web Content Accessibility Guidelines (WCAG) 2.2](https://www.w3.org/TR/WCAG22/)
- [Understanding Success Criterion 1.4.11: Non-text Contrast](https://www.w3.org/WAI/WCAG22/Understanding/non-text-contrast)
- [axe-core rules and limitations](https://github.com/dequelabs/axe-core)
