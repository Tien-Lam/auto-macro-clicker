# Branch Protection

## Current state

The repository is private and uses `main` as its default branch. GitHub branch protection and repository rulesets are unavailable for this private repository under the active account plan, so server-side protection cannot currently be enabled.

Verified on 2026-07-14:

```text
gh api repos/Tien-Lam/auto-macro-clicker/branches/main/protection
-> HTTP 403: Upgrade to GitHub Pro or make this repository public to enable this feature.

gh api repos/Tien-Lam/auto-macro-clicker/rulesets
-> HTTP 403: Upgrade to GitHub Pro or make this repository public to enable this feature.
```

Process controls reduce mistakes while enforcement is unavailable, but they are not equivalent to branch protection.

## Interim merge controls

- Keep direct pushes to `main` out of the normal workflow.
- Use a short-lived branch and open a pull request for implementation changes.
- Require the stable `Required CI` status to pass before merge.
- Include relevant local and manual validation in the pull request.
- Include clean-context adversarial review evidence for broad, native-input, security-sensitive, or release-candidate changes.
- Confirm the branch contains no unrelated changes before squash merge.

The CI workflow also runs after pushes to `main`; that is post-merge detection, not pre-merge enforcement.

## Enforcement settings

When the repository configuration supports protected private branches, apply these settings to `main`:

- Require a pull request before merging.
- Require `Required CI` to pass.
- Require the branch to be up to date before merge.
- Require conversation resolution.
- Block force pushes and branch deletion.
- Restrict bypass permissions to the minimum required maintainers.

Verify the active configuration through the GitHub API after applying it and update the current-state section with the verification date.
