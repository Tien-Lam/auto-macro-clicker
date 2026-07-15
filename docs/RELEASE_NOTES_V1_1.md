# Auto Macro Clicker 1.1.0

## Highlights

- Edit all keyboard, pointer, wheel, and wait-step fields without rebuilding a macro.
- Insert manual steps or record new input at an explicit position.
- Re-record one step or a contiguous selected range while preserving the surrounding timeline.
- Select adjacent or non-adjacent steps for bulk deletion and move contiguous selections as a stable block.
- Search step type, label, detail, enabled state, and timing metadata in long timelines.
- Use a polished responsive interface with persistent light, dark, and OLED themes.
- Use a stable required CI status backed by parallel frontend, MSRV, and pinned Rust validation jobs.

## Safety and compatibility

- Recording insert and replacement edits are applied atomically by the Rust backend. Discarding or failing a recording keeps the original timeline.
- Existing schema-version 1 macro JSON remains compatible; no macro migration is required.
- The global `Ctrl+Alt+Esc` emergency stop remains reserved for canceling native recording or playback.
- Windows native-input and installer acceptance procedures remain documented as reusable release checks.

## Known limitation

The private repository's current GitHub plan does not expose branch protection or repository rulesets. The stable `Required CI` check is ready to enforce when that repository capability becomes available; documented pull-request controls apply in the meantime.
