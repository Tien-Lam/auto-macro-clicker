# Protected Main Plan

## Decision

The repository stays private under the current GitHub plan for now.

GitHub branch protection and repository rulesets are not available for this private repository under the active plan, so `main` cannot currently be protected server-side. Until the repo is made public or moved to a plan that supports protected private branches, this project uses process-only gates.

This is an interim control. It reduces mistakes, but it is not equivalent to GitHub branch protection.

## Current Evidence

Verified on 2026-07-11 from the local checkout authenticated with `gh`:

```text
gh api repos/Tien-Lam/auto-macro-clicker/branches/main/protection
GET /repos/Tien-Lam/auto-macro-clicker/branches/main/protection -> 403
Upgrade to GitHub Pro or make this repository public to enable this feature.

gh api repos/Tien-Lam/auto-macro-clicker/rulesets
GET /repos/Tien-Lam/auto-macro-clicker/rulesets -> 403
Upgrade to GitHub Pro or make this repository public to enable this feature.

gh repo view Tien-Lam/auto-macro-clicker --json visibility,defaultBranchRef
visibility -> PRIVATE
defaultBranchRef.name -> main
```

The repository is currently private and uses `main` as the default branch.

## Interim Gates

These gates apply until GitHub can enforce them:

- Keep direct pushes to `main` out of the normal workflow.
- Use short-lived branches linked to Linear issues.
- Open a GitHub PR for each implementation change.
- Keep native-input changes in draft until the validation required by their linked Linear milestone is complete. The full live-desktop checklist is tracked by TIE-11 in v1.1 and is not a V1 merge gate; V1 must not claim that deferred checklist passed.
- Require the `Bun, TypeScript, Rust` CI workflow to pass before merge.
- Include local validation results in the PR body or PR comments.
- Include clean-context adversarial review evidence for broad, native-input, security-sensitive, or release-candidate changes.
- Squash merge after review and validation are complete.

The CI workflow still runs on pushes to `main`, but that is post-merge detection, not pre-merge enforcement.

## Manual Merge Checklist

Before merging into `main`, confirm:

- The PR links the relevant Linear issue.
- CI is green on the head commit.
- Required unit, integration, browser E2E, native acceptance, and adversarial review gates are recorded.
- The branch is not carrying unrelated changes.
- Any release, packaging, signing, or native-input limitation is documented.
- Linear is moved to Done only after required validation and review evidence exists.

## Enforced Protection Path

When the repo is public or the account/organization plan supports protected private branches, complete TIE-21 by enabling GitHub enforcement on `main`:

- Require pull requests before merging.
- Require the `Bun, TypeScript, Rust` status check.
- Require branches to be up to date before merge. If release urgency justifies disabling that setting, record the approver, reason, and follow-up restoration date in the PR and Linear issue.
- Require conversation resolution before merge.
- Block force pushes.
- Block branch deletion.
- Restrict bypass permissions to the minimum required maintainers.

After those settings are enabled, update this document with the date, settings, and verification command output.

## Linear Status

TIE-22 records this decision.

TIE-21 remains deferred until one of these is true:

- The repository is made public.
- GitHub Pro, Team, or another plan with private branch protection is active.
- The repository is moved to an organization/repository configuration where rulesets are available.
