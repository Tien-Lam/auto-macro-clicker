# Windows Installer Acceptance

Use this reusable checklist for packaging changes and release candidates. Pull requests and release evidence link here and record the result; they are not the source of truth for the procedure.

## Candidate

- Date and tester:
- Commit:
- Version:
- Installer filename:
- Installer SHA-256:
- Windows version:
- Account type:

## Checklist

- [ ] The hosted `Windows Installer Smoke` workflow passed for this candidate.
- [ ] Auto Macro Clicker is not already running or installed in the test profile.
- [ ] Install the exact candidate without `Run as administrator` and confirm installation completes without an unexpected elevation prompt.
- [ ] Launch from the installed shortcut and confirm the main window is responsive and no associated console window opens.
- [ ] Create a macro, close the app, reopen it, and confirm the macro remains.
- [ ] Start the app a second time and confirm it reuses the existing instance.
- [ ] Uninstall and confirm the application files, registration, and shortcuts are removed.
- [ ] Confirm user macro data remains after uninstall, then remove the test data.
- [ ] For public distribution, verify the installer and installed executable with `signtool verify /pa /all`.
- [ ] On a machine without WebView2, confirm the configured bootstrapper can install the runtime when network access is available.

## Result

Record each item as Pass, Fail, or Skipped with a reason.

- Overall result:
- Failed or skipped items and reasons:
- Linked PR/workflow run:
- Notes:
