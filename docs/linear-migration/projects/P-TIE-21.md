# Session Recovery

<!-- linear-source:e7fee4d5-b572-46fb-a72b-4ec50ea4c05f -->

Migrated from Linear on 8 October 2026. This preserves the original specification and dated history; historical workflow instructions and earlier pending statuses describe their original context. Current work is tracked in [GitHub Issues](https://github.com/Tien-Lam/auto-macro-clicker/issues) and [Projects](https://github.com/users/Tien-Lam/projects/4).

Auto Macro Clicker only. Deliver bounded, versioned device-local recovery for unsaved editor configuration, local macOS export-only drafts, and visual-condition drafts. Offer explicit Restore/Discard after reload; restore into draft state only, with conflict detection when source data changed or disappeared. Never implicitly save, activate triggers, authorize targets, or resume recording/playback. Preserve unsupported/corrupt recovery data with a visible warning. Existing auto-saved timeline changes already remain durable. Signing, Intel support, and live native/hardware acceptance are excluded. Completion requires integrated UI, fault/conflict tests, independent code/adversarial review, merged PR, and Required CI.

Original summary: Recover unsaved editor and visual-condition drafts explicitly after restart, without restoring native activity.

<details>
<summary>Original metadata and resource index</summary>

```json
{
  "id": "P-TIE-21",
  "uuid": "e7fee4d5-b572-46fb-a72b-4ec50ea4c05f",
  "icon": null,
  "color": "#4cb782",
  "name": "Session Recovery",
  "summary": "Recover unsaved editor and visual-condition drafts explicitly after restart, without restoring native activity.",
  "url": "https://linear.app/tienlam/project/session-recovery-0248ec5544d6",
  "resourceCount": 0,
  "createdAt": "2026-10-04T17:50:25.880Z",
  "updatedAt": "2026-10-04T18:32:57.241Z",
  "startedAt": "2026-10-04T17:50:25.942Z",
  "completedAt": "2026-10-04T18:32:57.240Z",
  "canceledAt": null,
  "startDate": "2026-10-04",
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

## Original discussion

<!-- linear-source:6908aca9-c165-4a84-a275-2c876cdd0dee -->

**Imported Linear comment** · Tien Long Lam · 2026-10-04T18:32:55.213Z

Delivered and verified.

- Feature PR #65 merged as 6aae2de: https://github.com/Tien-Lam/auto-macro-clicker/pull/65
- Test-only startup-race follow-up PR #66 merged as 61161dc: https://github.com/Tien-Lam/auto-macro-clicker/pull/66
- Required CI passed before both merges. Post-merge feature CI also passed: https://github.com/Tien-Lam/auto-macro-clicker/actions/runs/37224090842
- Independent code and clean-context adversarial review findings were fixed and regression-tested; reviewers reported no remaining blockers.
- Final local browser/accessibility suite: 155/155 at two workers. Bundle repeat run: 60/60. TypeScript: 164/164. Rust: 227 units and 16 integration tests. Lint, MSRV, web build, action pins, and PowerShell syntax passed.
- Local Apple Silicon development app rebuilt and receipt/executable/signature/source verified against clean main 61161dc4e92c4cd9c950fa32c42ce86924fbc0d8. QA matrix regenerated. No native GUI was launched, permissions requested, or input posted.
- Signing/distribution, Intel, and interactive/live/hardware acceptance remain excluded. Existing deferred project gates were not closed.

<details>
<summary>Comment provenance</summary>

```json
{
  "id": "6908aca9-c165-4a84-a275-2c876cdd0dee",
  "author": {
    "id": "9eae46f7-c527-49bc-8d6a-465118651013",
    "name": "Tien Long Lam"
  },
  "onBehalfOf": null,
  "createdAt": "2026-10-04T18:32:55.213Z",
  "updatedAt": "2026-10-04T18:32:55.168Z",
  "parentId": null,
  "resolvedAt": null,
  "quotedText": null,
  "attachments": []
}
```

</details>
