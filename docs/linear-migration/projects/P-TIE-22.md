# Complete Macro Bundles

<!-- linear-source:b3d6365f-4008-48c3-8873-9cf03435717d -->

Migrated from Linear on 8 October 2026. This preserves the original specification and dated history; historical workflow instructions and earlier pending statuses describe their original context. Current work is tracked in [GitHub Issues](https://github.com/Tien-Lam/auto-macro-clicker/issues) and [Projects](https://github.com/users/Tien-Lam/projects/4).

Auto Macro Clicker only. Deliver a strict bounded versioned bundle containing validated macro profiles, complete saved visual-condition plans/references, and optional tags/favorites. Integrated export/import UI must preview conflicts and selected entries before explicit import as new copies, remap identities and condition attachments consistently, and never overwrite existing macros. Imports remain manual/inactive as appropriate; no target authority or native activity is restored. Validate the entire selected transaction before writes; recover safely across failures/crashes so partial imports cannot become runnable without their guards. Preserve unrelated unsupported stored entries. Keep existing JSON workflows compatible. Signing, Intel support, and live native/hardware acceptance are excluded. Completion requires tests, independent code/adversarial review, merged PR, and Required CI.

Original summary: Export and safely import macros with saved visual conditions and optional library organization in one portable bundle.

<details>
<summary>Original metadata and resource index</summary>

```json
{
  "id": "P-TIE-22",
  "uuid": "b3d6365f-4008-48c3-8873-9cf03435717d",
  "icon": null,
  "color": "#f7c8c1",
  "name": "Complete Macro Bundles",
  "summary": "Export and safely import macros with saved visual conditions and optional library organization in one portable bundle.",
  "url": "https://linear.app/tienlam/project/complete-macro-bundles-409b8c711deb",
  "resourceCount": 0,
  "createdAt": "2026-10-04T17:50:29.358Z",
  "updatedAt": "2026-10-04T18:32:58.595Z",
  "startedAt": "2026-10-04T17:50:29.946Z",
  "completedAt": "2026-10-04T18:32:58.594Z",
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

<!-- linear-source:bdf89812-614f-45fa-a7af-4cf58afb2b28 -->

**Imported Linear comment** · Tien Long Lam · 2026-10-04T18:32:56.233Z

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
  "id": "bdf89812-614f-45fa-a7af-4cf58afb2b28",
  "author": {
    "id": "9eae46f7-c527-49bc-8d6a-465118651013",
    "name": "Tien Long Lam"
  },
  "onBehalfOf": null,
  "createdAt": "2026-10-04T18:32:56.233Z",
  "updatedAt": "2026-10-04T18:32:56.171Z",
  "parentId": null,
  "resolvedAt": null,
  "quotedText": null,
  "attachments": []
}
```

</details>
