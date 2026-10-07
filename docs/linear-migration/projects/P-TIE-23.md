# Macro Preview & Debugging

<!-- linear-source:1709fee4-1f46-49f7-8755-fe3f4f87a4d2 -->

Migrated from Linear on 8 October 2026. This preserves the original specification and dated history; historical workflow instructions and earlier pending statuses describe their original context. Current work is tracked in [GitHub Issues](https://github.com/Tien-Lam/auto-macro-clicker/issues) and [Projects](https://github.com/users/Tien-Lam/projects/4).

Auto Macro Clicker only. Deliver an advisory, input-free macro preview/debugger for current Windows editor input and inspected/export-only schema-v2 profiles, including foreign read-only profiles.

Acceptance criteria:

- Explicitly build a scenario and step through scheduled waits/actions, pointer coordinates, and hypothetical held keys/buttons without native dispatch, capture, focus, permission requests, or storage writes.
- Read the existing visual-condition plan with a clearly labeled saved/current-draft source. Match, mismatch, and capture-failure outcomes are user-selected hypotheses; unspecified outcomes stop at the condition. Capture errors are never treated as mismatches.
- Reflect current scheduler order: start delay outside active-time cap, action delay before guard, explicit waits ignoring delayMs, forward-only skip/jump/stop, held-input refusal at visual guards, held inputs carried across repeats, and partial stop-after waits.
- Add conservative configured-branch reachability and scenario-specific hold/release diagnostics. Never claim native readiness, safe playback, actual pixel matches, target mapping, delivery, or successful cleanup.
- Bound simulation work, trace rows, findings, held-state snapshots, and repeat expansion; truncation is visible, not completion.
- Changes to input/visual source or selection invalidate stale preview/scenario state. Preserve all profile bytes, targets, triggers, existing workflows, and unsupported-data handling.
- Keyboard-accessible UI in the existing three-pane workbench, all themes at 1040x680; deterministic unit/browser/axe tests including invalid data, branch failures, repeats, limits, and no native calls.
- Independent code and clean-context adversarial reviews resolved; merge PR only after Required CI.

Excluded: new persisted schemas, native playback changes, permissions/live desktop/hardware/manual acceptance, Apple Developer signing/public distribution, Intel, templates/parameters, and execution history.

Original summary: Input-free step-through macro simulation with hypothetical visual branches, timing, held-input state, and bounded diagnostics.

<details>
<summary>Original metadata and resource index</summary>

```json
{
  "id": "P-TIE-23",
  "uuid": "1709fee4-1f46-49f7-8755-fe3f4f87a4d2",
  "icon": null,
  "color": "#bec2c8",
  "name": "Macro Preview & Debugging",
  "summary": "Input-free step-through macro simulation with hypothetical visual branches, timing, held-input state, and bounded diagnostics.",
  "url": "https://linear.app/tienlam/project/macro-preview-and-debugging-a1424e51988a",
  "resourceCount": 0,
  "createdAt": "2026-10-06T12:01:01.620Z",
  "updatedAt": "2026-10-06T12:43:32.760Z",
  "startedAt": "2026-10-06T12:01:01.693Z",
  "completedAt": "2026-10-06T12:43:32.758Z",
  "canceledAt": null,
  "startDate": "2026-10-06",
  "startDateResolution": null,
  "targetDate": null,
  "targetDateResolution": null,
  "priority": {
    "value": 0,
    "name": "No priority"
  },
  "labels": [],
  "initiatives": [
    {
      "id": "b330e208-9d7a-41e8-ab79-f7b8d5b86f05",
      "name": "Auto Macro Clicker"
    }
  ],
  "lead": {},
  "leadTeam": {
    "id": "7a88d71d-eac6-404e-a83d-f3b37d5c6efa",
    "name": "Tien's Team",
    "key": "TIE"
  },
  "status": {
    "id": "61cb7c98-0b4a-4f7f-87f7-5b5e1a318774",
    "name": "Completed",
    "type": "completed"
  },
  "teams": [
    {
      "id": "7a88d71d-eac6-404e-a83d-f3b37d5c6efa",
      "name": "Tien's Team",
      "key": "TIE"
    }
  ],
  "members": [],
  "milestones": []
}
```

</details>
