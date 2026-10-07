# macOS Compatibility

<!-- linear-source:66df4cd7-e87e-4ddf-abbd-3008f9568f2a -->

Migrated from Linear on 8 October 2026. This preserves the original specification and dated history; historical workflow instructions and earlier pending statuses describe their original context. Current work is tracked in [GitHub Issues](https://github.com/Tien-Lam/auto-macro-clicker/issues) and [Projects](https://github.com/users/Tien-Lam/projects/4).

Current scope is Apple Silicon development and evidence for native safety, permissions, exact-window targeting, recording, playback, emergency stop, lifecycle cleanup, accessibility, and CI. Live development-host checks use exact local build identity and remain distinct from release evidence. Windows remains the only supported release platform.

Apple Developer Program membership, Developer ID signing, notarization, stapling, Gatekeeper distribution, signed-update identity, clean-user installation, and public macOS release approval are deferred under [TIE-265](https://github.com/Tien-Lam/auto-macro-clicker/issues/224). No credentialed macOS candidate or release claim is planned now. Intel support is excluded unless separately requested.

Canonical technical plan: `docs/MACOS_COMPATIBILITY_PLAN.md` in the Auto Macro Clicker repository. Any future public distribution requires an explicit decision to reactivate [TIE-265](https://github.com/Tien-Lam/auto-macro-clicker/issues/224) and complete its release-specific gates.

Original summary: Apple Silicon autonomous phases complete; live native/hardware/accessibility acceptance pending; signed distribution deferred.

<details>
<summary>Original metadata and resource index</summary>

```json
{
  "id": "P-TIE-2",
  "uuid": "66df4cd7-e87e-4ddf-abbd-3008f9568f2a",
  "icon": "Apple",
  "color": "#A855F7",
  "name": "macOS Compatibility",
  "summary": "Apple Silicon autonomous phases complete; live native/hardware/accessibility acceptance pending; signed distribution deferred.",
  "url": "https://linear.app/tienlam/project/macos-compatibility-4883fa245d79",
  "resourceCount": 0,
  "createdAt": "2026-07-17T05:18:52.604Z",
  "updatedAt": "2026-10-04T17:45:40.593Z",
  "startedAt": "2026-10-04T17:45:40.591Z",
  "completedAt": null,
  "canceledAt": null,
  "startDate": "2026-10-04",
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
    "id": "01fba55f-4f73-49d5-98ad-fb7eae790683",
    "name": "In Progress",
    "type": "started"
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
  "milestones": [
    {
      "id": "e0ab7882-2e0f-4555-ae56-be8e9ada6eb6",
      "name": "Phase 0 — Feasibility & Support Decision",
      "description": "Completed historical feasibility exception containing signed development-host probes from before the autonomous sequencing policy. It justifies continued fail-closed implementation only; none of its live observations satisfies a Final Phase row or enables a capability, platform, or release claim.",
      "targetDate": null,
      "progress": "100%"
    },
    {
      "id": "5a0f3e4a-72c4-41e1-aa43-b041906e3be3",
      "name": "Phase 1 — Schema v2 & Storage Safety",
      "description": "Introduce platform-explicit persisted contracts without native macOS dispatch. Exit only when Windows v1 behavior is unchanged and foreign/unknown data is preserved but inactive.",
      "targetDate": null,
      "progress": "100%"
    },
    {
      "id": "c92b8851-da32-4d60-8627-40bee30e45a0",
      "name": "Phase 2 — Backend & Capability Contracts",
      "description": "Create explicit Windows, macOS, and unsupported platform boundaries plus synchronized capability IPC. Exit with Windows acceptance green and a deliberately unavailable macOS backend compiling.",
      "targetDate": null,
      "progress": "100%"
    },
    {
      "id": "d8a09feb-9987-45ba-8c17-b3db19a4fcfb",
      "name": "Phase 3 — Permissions & Exact-Window Safety",
      "description": "Implement TCC capability handling, safe target discovery, session-bound identity, focus proof, pointer ownership, deterministic contracts, and a signed opt-in matrix runner. Exit on reviewed implementation and non-interactive evidence; live TCC, target, display, lifecycle, and hardware execution remains unpassed in the Final Phase. Production recording and dispatch stay disabled.",
      "targetDate": null,
      "progress": "100%"
    },
    {
      "id": "508d1ef1-25ac-4871-b30c-2a6238211fc1",
      "name": "Phase 4 — Emergency Stop & Recording",
      "description": "Implement emergency-first shortcut ownership and the session-isolated macOS recorder behind disabled native capability gates. Exit on deterministic state-machine, translation, teardown, race, and harness-build evidence; real hotkey timing, event-tap capture, TCC changes, Secure Input, and lifecycle execution remains unpassed in the Final Phase.",
      "targetDate": null,
      "progress": "100%"
    },
    {
      "id": "62240466-5555-4817-ac6a-6b2aee60ac36",
      "name": "Phase 5 — Playback & Held-Input Cleanup",
      "description": "Implement selected-window foreground playback, final destination gates, cancellation, held-input tracking, cleanup, and deterministic observer/harness coverage behind disabled native capability gates. Global playback remains excluded and receives refusal-only coverage. Exit on automated contracts and reviewable signed harnesses; live delivery and cleanup evidence remains unpassed in the Final Phase.",
      "targetDate": null,
      "progress": "100%"
    },
    {
      "id": "9d4a6193-6489-4541-8a28-22b21fa4d283",
      "name": "Phase 6 — Renderer Parity & Automated Platform QA",
      "description": "Complete capability-driven UX, Mac terminology, stale-target recovery, keyboard accessibility, deterministic WKWebView/browser coverage, and automated platform-QA aggregation. Exit on unattended tests and explicit unverified states; physical gamepads, VoiceOver, live OS/display/TCC/lifecycle execution, and human observation remains unpassed in the Final Phase.",
      "targetDate": null,
      "progress": "100%"
    },
    {
      "id": "ee565f88-9888-4a85-b47d-54cfca222de0",
      "name": "Phase 7 — Distribution Automation & Release Readiness",
      "description": "Implement platform packaging, icon/configuration, hardened-runtime and entitlement policy, credential-injected signing/notarization automation, artifact verification, security triage, and draft distribution documentation without requiring live credentials. Exit on deterministic pipeline and unsigned/ad-hoc fixture evidence; credentialed signing, notarization, clean-user installation, Intel hardware, and release approval remains unpassed in the Final Phase.",
      "targetDate": null,
      "progress": "100%"
    },
    {
      "id": "de7c72a2-a9f6-42c2-bbc5-aab943349339",
      "name": "Final Phase — Live Development Validation & Deferred Release",
      "description": "Complete live Apple Silicon safety, TCC, target, recording, playback, emergency, lifecycle, hardware, and accessibility checks using exact reviewed local development builds. Record unavailable or blocked rows; development evidence never approves public distribution. Windows native regression remains independent. Credentialed signing, notarization, clean-user install, signed-update continuity, final release review, and publication are deferred under [TIE-265](https://linear.app/tienlam/issue/TIE-265/deferred-apple-developer-credentials-and-signed-macos-distribution) and remain unpassed. Global macOS playback remains excluded.",
      "targetDate": null,
      "progress": "1%"
    }
  ]
}
```

</details>

## Original discussion

<!-- linear-source:6f01b679-c0dd-4d7e-9f25-54d35307f33e -->

**Imported Linear comment** · Tien Long Lam · 2026-07-17T07:24:06.268Z

Planning structure created from `docs/MACOS_COMPATIBILITY_PLAN.md`.

- 8 milestones, each with one phase-gate parent issue
- 62 detailed sub-issues with scoped acceptance criteria and safety/validation requirements
- Critical path: Phase 0 → Phase 1 → Phase 2 → (Phase 3 target safety + Phase 4 emergency/recording) → Phase 5 playback/cleanup → Phase 6 renderer/QA → Phase 7 signed release
- The Phase 0 App Store disposition is related but not on the direct-download critical path
- Completed foundation work TIE-13, TIE-12, and TIE-20 is linked as related context rather than duplicated
- No cycle, assignee, due date, milestone target date, or project target date was invented; project remains High priority and Planned

The phase gates are blocked by their required evidence/acceptance issues, and technical cross-dependencies are linked at the sub-issue level.

<details>
<summary>Comment provenance</summary>

```json
{
  "id": "6f01b679-c0dd-4d7e-9f25-54d35307f33e",
  "author": {
    "id": "9eae46f7-c527-49bc-8d6a-465118651013",
    "name": "Tien Long Lam"
  },
  "onBehalfOf": null,
  "createdAt": "2026-07-17T07:24:06.268Z",
  "updatedAt": "2026-07-17T07:24:06.217Z",
  "parentId": null,
  "resolvedAt": null,
  "quotedText": null,
  "attachments": []
}
```

</details>

---

<!-- linear-source:44cc0e09-95f2-40bb-b1e9-dacdaf8eaa77 -->

**Imported Linear comment** · Tien Long Lam · 2026-10-04T17:45:46.049Z

Parallel completion audit: all autonomous Phase 0–7 milestones are complete; 63/80 issues are Done. The remaining 17 comprise live native/hardware/human validation plus explicitly deferred release/Intel gates. No unfinished in-scope autonomous implementation ticket or credible engineering gap was established. Corrected the stale Planned project state to In Progress; neither the project nor live acceptance issues were closed.

Clean source `4ff75a4b6c121d9f69c302edfa6bd7c57910b75c` has green [Required CI 37221016341](https://github.com/Tien-Lam/auto-macro-clicker/actions/runs/37221016341). The local Apple Silicon development receipt and QA matrix are current-source-bound; independent read-only receipt verification passed. All seven live/manual QA rows remain unverified and support claims remain disabled. The bundle was not launched for live input.

Apple Developer signing/public distribution and Intel support remain deferred. Existing current-scope requirements still include real TCC, exact-window focus/refusal, emergency/recording/playback/held-release, lifecycle/display/controller and human WKWebView/VoiceOver evidence; mock/fixture work cannot substitute. No other app project was changed.

<details>
<summary>Comment provenance</summary>

```json
{
  "id": "44cc0e09-95f2-40bb-b1e9-dacdaf8eaa77",
  "author": {
    "id": "9eae46f7-c527-49bc-8d6a-465118651013",
    "name": "Tien Long Lam"
  },
  "onBehalfOf": null,
  "createdAt": "2026-10-04T17:45:46.049Z",
  "updatedAt": "2026-10-04T17:45:45.757Z",
  "parentId": null,
  "resolvedAt": null,
  "quotedText": null,
  "attachments": []
}
```

</details>
