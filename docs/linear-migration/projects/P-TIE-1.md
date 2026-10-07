# Windows Releases & Delivery History

<!-- linear-source:69bd0133-c3a8-4441-848c-59a40c0f76a1 -->

Migrated from Linear on 8 October 2026. This preserves the original specification and dated history; historical workflow instructions and earlier pending statuses describe their original context. Current work is tracked in [GitHub Issues](https://github.com/Tien-Lam/auto-macro-clicker/issues) and [Projects](https://github.com/users/Tien-Lam/projects/4).

Historical record for completed and canceled Windows delivery through V1.2. It retains the shipped milestones and durable delivery-workflow resources.

Active Windows work is tracked separately in **Windows Reliability & Polish** and **Windows Targeting & Visual Conditions**.

GitHub repository: [Tien-Lam/auto-macro-clicker](https://github.com/Tien-Lam/auto-macro-clicker)

Original summary: Completed and canceled Windows V1–V1.2 delivery work.

<details>
<summary>Original metadata and resource index</summary>

```json
{
  "id": "P-TIE-1",
  "uuid": "69bd0133-c3a8-4441-848c-59a40c0f76a1",
  "icon": null,
  "color": "#2563EB",
  "name": "Windows Releases & Delivery History",
  "summary": "Completed and canceled Windows V1–V1.2 delivery work.",
  "url": "https://linear.app/tienlam/project/windows-releases-and-delivery-history-c5cc02d857d6",
  "resourceCount": 0,
  "createdAt": "2026-07-09T14:31:03.972Z",
  "updatedAt": "2026-07-17T05:20:08.366Z",
  "startedAt": "2026-07-09T14:38:13.430Z",
  "completedAt": "2026-07-17T05:18:48.792Z",
  "canceledAt": null,
  "startDate": "2026-07-09",
  "startDateResolution": null,
  "targetDate": null,
  "targetDateResolution": null,
  "priority": {
    "value": 2,
    "name": "High"
  },
  "labels": [],
  "initiatives": [
    {
      "id": "b330e208-9d7a-41e8-ab79-f7b8d5b86f05",
      "name": "Auto Macro Clicker"
    }
  ],
  "lead": {
    "id": "9eae46f7-c527-49bc-8d6a-465118651013",
    "name": "Tien Long Lam"
  },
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
  "members": [
    {
      "id": "9eae46f7-c527-49bc-8d6a-465118651013",
      "name": "Tien Long Lam",
      "email": "lamtienlong9@gmail.com"
    }
  ],
  "milestones": []
}
```

</details>

## Dated status updates

### 2026-07-09T14:55:16.596Z — Tien Long Lam

<!-- linear-source:65c17a26-962a-41b2-aebb-d63139c88236 -->

Published the local project to GitHub and connected the repo/project links in both directions.

GitHub repository: https://github.com/Tien-Lam/auto-macro-clicker
Linear project: https://github.com/Tien-Lam/auto-macro-clicker/blob/main/docs/linear-migration/projects/P-TIE-1.md

Testing/review flow is now documented in the repo (`docs/WORKFLOW.md`), represented in GitHub CI (`.github/workflows/ci.yml`), and mirrored in Linear via the project description and workflow document. Testing is a required gate before Done; review is handled through Linear In Review plus GitHub PR review for branch-based work.

Changes recorded with this update:

**Status**: In Progress
**Lead**: Tien Long Lam assigned
**Start date** set to Jul 9th

_Progress since Jul 9_:
— **V1 Foundation** added: 100% · Jul 10
— **V1 Acceptance & Hardening** added: 0% · Jul 24
— **Post-V1 Reliability** added: 0% · Aug 7

<details>
<summary>Update provenance</summary>

```json
{
  "id": "65c17a26-962a-41b2-aebb-d63139c88236",
  "health": "onTrack",
  "url": "https://linear.app/tienlam/project/windows-releases-and-delivery-history-c5cc02d857d6/activity#project-update-65c17a26",
  "createdAt": "2026-07-09T14:55:16.596Z",
  "updatedAt": "2026-07-09T14:55:18.281Z",
  "editedAt": null,
  "archivedAt": "2026-08-18T05:04:03.178Z",
  "isDiffHidden": false,
  "user": {
    "id": "9eae46f7-c527-49bc-8d6a-465118651013",
    "name": "Tien Long Lam"
  },
  "type": "project",
  "project": {
    "id": "69bd0133-c3a8-4441-848c-59a40c0f76a1",
    "name": "Windows Releases & Delivery History"
  }
}
```

</details>

---

### 2026-07-09T15:19:36.888Z — Tien Long Lam

<!-- linear-source:33bcad44-d402-4b0f-8ee7-b0b59d340607 -->

Integrated explicit unit, integration, browser e2e, native acceptance, and adversarial review gates into the repo workflow.

Repo changes pushed to GitHub commit `6552a89`:

- `bun run test` now runs TypeScript unit tests, Rust unit tests, Rust integration smoke tests, and Playwright browser e2e.
- GitHub CI runs lint, frontend build, Playwright browser install, unit, integration smoke, browser e2e, and full Rust backend tests.
- Native input acceptance is now a reusable document, not a reused issue checklist.
- Adversarial review is documented as a separate clean-context Codex agent pass.
- Tauri icon was committed so GitHub Rust/Tauri builds can find `src-tauri/icons/icon.ico`.

Local validation passed: `bun run lint`, `bun run web:build`, `bun run test`, and `cargo test --manifest-path src-tauri/Cargo.toml`.

GitHub also reported Dependabot security alerts on push; those should be handled as separate dependency-review work.

Changes recorded with this update:

**Status**: In Progress
**Priority**: High
**Lead**: Tien Long Lam assigned
**Start date** set to Jul 9th

_Progress since Jul 9_:
— **V1 Foundation** added: 100% · Jul 10
— **V1 Acceptance & Hardening** added: 8% · Jul 24
— **Post-V1 Reliability** added: 0% · Aug 7

<details>
<summary>Update provenance</summary>

```json
{
  "id": "33bcad44-d402-4b0f-8ee7-b0b59d340607",
  "health": "onTrack",
  "url": "https://linear.app/tienlam/project/windows-releases-and-delivery-history-c5cc02d857d6/activity#project-update-33bcad44",
  "createdAt": "2026-07-09T15:19:36.888Z",
  "updatedAt": "2026-07-09T15:19:39.263Z",
  "editedAt": null,
  "archivedAt": "2026-08-18T05:04:03.178Z",
  "isDiffHidden": false,
  "user": {
    "id": "9eae46f7-c527-49bc-8d6a-465118651013",
    "name": "Tien Long Lam"
  },
  "type": "project",
  "project": {
    "id": "69bd0133-c3a8-4441-848c-59a40c0f76a1",
    "name": "Windows Releases & Delivery History"
  }
}
```

</details>

---

### 2026-07-14T11:36:06.876Z — Tien Long Lam

<!-- linear-source:95bd8a75-5391-41b2-8025-28be2db26fba -->

Wrapped up the Windows acceptance and hardening pass, so the app is in a much more reliable place for real desktop use.

Over the past few days I closed the manual Windows acceptance pass, added a global emergency stop hotkey, and fixed several native playback and input-safety problems around stopping, held inputs, and pointer actions. I also tightened permissions and failure messaging, expanded the native test harness, enforced the declared Rust toolchain checks in CI, and cleaned up the GitHub workflow path.

That work completed the acceptance and hardening milestone. The focus now shifts to v1.1: editable macro steps, a UI refresh, and a faster main-branch validation path with clearer required checks.

Changes recorded with this update:

**Status**: In Progress
**Priority**: High
**Lead**: Tien Long Lam assigned
**Start date** set to Jul 9th

_Progress since Jul 9_:
— **V1 Foundation** added: 100% · Jul 14
— **Post-V1 Reliability** added: 100% · Jul 14
— **V1 Acceptance & Hardening** added: 100% · Jul 14
— **V1.1** added: 5%

<details>
<summary>Update provenance</summary>

```json
{
  "id": "95bd8a75-5391-41b2-8025-28be2db26fba",
  "health": "onTrack",
  "url": "https://linear.app/tienlam/project/windows-releases-and-delivery-history-c5cc02d857d6/activity#project-update-95bd8a75",
  "createdAt": "2026-07-14T11:36:06.876Z",
  "updatedAt": "2026-07-14T11:36:09.240Z",
  "editedAt": null,
  "archivedAt": "2026-08-18T05:04:03.178Z",
  "isDiffHidden": false,
  "user": {
    "id": "9eae46f7-c527-49bc-8d6a-465118651013",
    "name": "Tien Long Lam"
  },
  "type": "project",
  "project": {
    "id": "69bd0133-c3a8-4441-848c-59a40c0f76a1",
    "name": "Windows Releases & Delivery History"
  }
}
```

</details>
