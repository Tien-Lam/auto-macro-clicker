# GitHub work and delivery

Use the following GitHub products for **Auto Macro Clicker**.

| Product                                                                                   | Responsibility                                                                                      |
| ----------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------- |
| [GitHub Issues](https://github.com/Tien-Lam/auto-macro-clicker/issues)                    | Scope, bugs/features, ownership, decisions, native sub-issues/dependencies and acceptance evidence. |
| [GitHub Projects — Auto Macro Clicker](https://github.com/users/Tien-Lam/projects/4)      | Status, priority and workstream. Use this existing board for the repository.                        |
| [GitHub repository milestones](https://github.com/Tien-Lam/auto-macro-clicker/milestones) | Delivery phases and their exit gates.                                                               |
| [GitHub Pull Requests](https://github.com/Tien-Lam/auto-macro-clicker/pulls)              | Review and merge of code and Markdown documentation.                                                |
| [GitHub Actions](https://github.com/Tien-Lam/auto-macro-clicker/actions)                  | Automated checks, builds and authorized publication through the repository's existing workflows.    |
| [GitHub Releases](https://github.com/Tien-Lam/auto-macro-clicker/releases)                | Versioned release notes and distributable artifacts when the product has a release.                 |
| [GitHub Wiki](https://github.com/Tien-Lam/auto-macro-clicker/wiki)                        | Navigation to canonical repository docs and work tracking.                                          |

## Issue lifecycle

- Read the issue and discussion before implementing. Confirm workstream, milestone, parent gate, labels, priority, acceptance criteria and native blocked-by relations.
- Keep independently deliverable work in native sub-issues. Add native issue dependencies for prerequisites; do not start work while required blockers remain unfinished.
- Assign active work and set Project Status to In Progress. Use a short-lived branch and name the GitHub issue in the pull request title.
- Record scope changes, decisions and blockers on the GitHub issue. Keep acceptance evidence and capability limits explicit. A migration or merge alone does not satisfy acceptance.
- Commit intended files and record exact commit/tree SHAs plus appropriate verification before In Review. Use the repository’s independent review requirements and resolve findings.
- Close as completed and set Done only after required acceptance, checks, review and merge. Canceled work closes as not planned; retain its reason and replacement. Keep unresolved acceptance gaps open.
- Manual validation remains in the workstream’s final milestone, after its automated gates. Preserve the repository’s native input, installed-device and release authorization boundaries.

## Pull requests

Link the owning GitHub issue and summarize the concrete outcome, verification, risks and review evidence. Legacy TIE identifiers are historical aliases; the title of each imported issue names its own. New work uses GitHub issue numbers. Full temporary reports and captures remain in ignored local work folders; save concise durable evidence on the issue and PR. Do not add transient status tables outside the project board.

## Documentation

Keep README.md, AGENTS.md and repository Markdown documentation (normally docs/) canonical and review changes through GitHub Pull Requests. Update the existing document alongside the related implementation; keep specifications, architecture, setup, testing, review and publishing procedures with the source. Operational runbooks belong in Tien-Lam/runbooks. An existing GitHub Wiki is a navigation index linking to these documents, GitHub Issues and GitHub Projects; do not duplicate specifications, workflows or live task status there. Put temporary plans, full QA captures and full review reports in ignored local work folders, and concise durable acceptance evidence on the issue and PR.

GitHub Issues and GitHub Projects own current work. Do not create or update Linear tasks or mirror contributor reports into Linear. Keep the imported IDs, attribution and dated evidence on the issues unchanged.

## Imported history

Issues with a `[TIE-…]` title came from Linear on 8 October 2026. GitHub's dates on them are migration dates; each issue names its original author, dates and status. The archived label preserves Linear's archive flag. The imported plans, project pages and cross-references were removed from the repository once the work had moved on. They remain readable at [the last commit that had them](https://github.com/Tien-Lam/auto-macro-clicker/tree/57dfa21b5bce9dc0dae880212df4e044c720383e/docs/linear-migration).
