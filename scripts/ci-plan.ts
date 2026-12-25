import { execFileSync } from "node:child_process";
import { appendFileSync } from "node:fs";
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";

/** The CI jobs, or parts of jobs, that a change needs. */
export interface CiPlan {
  frontend: boolean;
  e2e: boolean;
  windows: boolean;
  macos: boolean;
}

const everything: CiPlan = { frontend: true, e2e: true, windows: true, macos: true };
const nothing: CiPlan = { frontend: false, e2e: false, windows: false, macos: false };
const unitOnly: CiPlan = { ...nothing, frontend: true };

// The first matching rule decides. A path that no rule names runs everything,
// so a new kind of file is checked in full until someone classifies it.
const rules: Array<[RegExp, CiPlan]> = [
  [/^\.github\/workflows\/ci\.yml$/, everything],
  [/^scripts\/ci-plan\.ts$/, everything],
  [/^(docs\/|[^/]+\.md$|\.github\/[^/]+$)/, nothing],
  [/^\.github\/workflows\//, unitOnly],
  [/^tests\/unit\//, unitOnly],
  [/^(tests\/e2e\/|playwright\.config\.ts$)/, { ...unitOnly, e2e: true }],
  [/^(src\/|index\.html$)/, { ...everything, windows: false }],
  [/^(src-tauri\/|\.cargo\/|rust-toolchain\.toml$)/, { ...everything, e2e: false }],
  [/^tests\/fixtures\/macos-/, { ...unitOnly, macos: true }],
  [/^scripts\/(lib\/)?([a-z]+-)?macos-[^/]+$/, { ...unitOnly, macos: true }],
];

export function planForPaths(paths: string[]): CiPlan {
  // No paths means that the change could not be read, not that it is empty.
  if (paths.length === 0) return { ...everything };
  const plan = { ...nothing };
  for (const path of paths) {
    const needed = rules.find(([pattern]) => pattern.test(path))?.[1] ?? everything;
    plan.frontend ||= needed.frontend;
    plan.e2e ||= needed.e2e;
    plan.windows ||= needed.windows;
    plan.macos ||= needed.macos;
  }
  return plan;
}

/**
 * The macOS job costs more than all the others together, so it runs after the
 * merge. Starting the workflow by hand runs it on a branch.
 */
export function planForPullRequest(paths: string[]): CiPlan {
  return { ...planForPaths(paths), macos: false };
}

/** What a merge still needs when its pull request passed with the same files. */
export function planAfterPassingPullRequest(paths: string[]): CiPlan {
  return { ...nothing, macos: planForPaths(paths).macos };
}

// Only runs on main save the caches that pull requests restore, so a change to
// any of these must run on main even when its pull request already passed.
const cacheInputs =
  /^(src-tauri\/Cargo\.(toml|lock)|rust-toolchain\.toml|mise\.toml|\.cargo\/.*|package\.json|bun\.lock|\.github\/workflows\/ci\.yml)$/;

export function changesCacheInputs(paths: string[]): boolean {
  return paths.some((path) => cacheInputs.test(path));
}

function git(...args: string[]): string {
  return execFileSync("git", args, { encoding: "utf8" }).trim();
}

function changedPaths(): string[] {
  // HEAD is the pull request's merge commit or the squash commit on main, so
  // its first parent is the base. Renames count as both paths.
  return git("diff", "--name-only", "--no-renames", "-z", "HEAD^1", "HEAD")
    .split("\0")
    .filter(Boolean);
}

async function github<T>(path: string): Promise<T> {
  const response = await fetch(
    `${process.env.GITHUB_API_URL}/repos/${process.env.GITHUB_REPOSITORY}/${path}`,
    {
      headers: {
        Accept: "application/vnd.github+json",
        Authorization: `Bearer ${process.env.GH_TOKEN}`,
      },
    },
  );
  if (!response.ok) throw new Error(`GitHub API returned ${response.status} for ${path}`);
  return (await response.json()) as T;
}

/** Whether a merged pull request passed Required CI with exactly these files. */
async function alreadyPassed(sha: string): Promise<boolean> {
  const tree = git("rev-parse", "HEAD^{tree}");
  const pulls = await github<Array<{ merge_commit_sha: string | null; head: { sha: string } }>>(
    `commits/${sha}/pulls`,
  );
  for (const pull of pulls) {
    if (pull.merge_commit_sha !== sha) continue;
    const head = await github<{ tree: { sha: string } }>(`git/commits/${pull.head.sha}`);
    if (head.tree.sha !== tree) continue;
    const checks = await github<{
      check_runs: Array<{ conclusion: string | null; app: { slug: string } | null }>;
    }>(`commits/${pull.head.sha}/check-runs?check_name=Required%20CI&filter=latest`);
    const required = checks.check_runs.filter((check) => check.app?.slug === "github-actions");
    if (required.length > 0 && required.every((check) => check.conclusion === "success")) {
      return true;
    }
  }
  return false;
}

/** GitHub evicts a cache after a week without use; only a run on main restores it. */
async function mainCachesExist(): Promise<boolean> {
  for (const key of ["msrv", "quality", "macos-compatibility"]) {
    const caches = await github<{ total_count: number }>(
      `actions/caches?ref=refs/heads/main&key=v0-rust-${key}`,
    );
    if (caches.total_count === 0) return false;
  }
  return true;
}

async function planForEvent(): Promise<{ plan: CiPlan; reason: string }> {
  const event = process.env.GITHUB_EVENT_NAME;
  if (event === "pull_request") {
    return { plan: planForPullRequest(changedPaths()), reason: "files changed by the pull request" };
  }
  if (event === "push") {
    try {
      const paths = changedPaths();
      if (
        !changesCacheInputs(paths) &&
        (await alreadyPassed(process.env.GITHUB_SHA ?? "")) &&
        (await mainCachesExist())
      ) {
        return {
          plan: planAfterPassingPullRequest(paths),
          reason: "the pull request passed with the same files",
        };
      }
    } catch (error) {
      console.error(`Running everything: ${error instanceof Error ? error.message : error}`);
    }
  }
  return { plan: { ...everything }, reason: "full run" };
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const { plan, reason } = await planForEvent();
  const lines = Object.entries(plan).map(([name, needed]) => `${name}=${needed}`);
  console.log([`Plan: ${reason}`, ...lines].join("\n"));
  if (process.env.GITHUB_OUTPUT) {
    appendFileSync(process.env.GITHUB_OUTPUT, `${lines.join("\n")}\n`);
  }
}
