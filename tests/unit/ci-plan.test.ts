import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { parse } from "yaml";
import {
  changesCacheInputs,
  planAfterPassingPullRequest,
  planForPaths,
  planForPullRequest,
} from "../../scripts/ci-plan";

const all = { frontend: true, e2e: true, windows: true, macos: true };
const none = { frontend: false, e2e: false, windows: false, macos: false };

describe("CI plan", () => {
  it.each([
    [["docs/TESTING.md", "README.md", ".github/dependabot.yml"], none],
    [["src-tauri/src/lib.rs", "docs/macro-schema.md"], { ...all, e2e: false }],
    [["rust-toolchain.toml"], { ...all, e2e: false }],
    [["src/App.tsx"], { ...all, windows: false }],
    [["src/App.tsx", "src-tauri/src/lib.rs"], all],
    [["tests/unit/shortcut.test.ts"], { ...none, frontend: true }],
    [["tests/e2e/app.spec.ts"], { ...none, frontend: true, e2e: true }],
    [["scripts/generate-macos-platform-qa.ts"], { ...none, frontend: true, macos: true }],
    [["scripts/lib/macos-build-identity.ts"], { ...none, frontend: true, macos: true }],
    [["tests/fixtures/macos-security-policy.json"], { ...none, frontend: true, macos: true }],
    [[".github/workflows/windows-installer-smoke.yml"], { ...none, frontend: true }],
  ])("plans %j", (paths, expected) => {
    expect(planForPaths(paths)).toEqual(expected);
  });

  it.each([
    "bun.lock",
    "package.json",
    "mise.toml",
    "vite.config.ts",
    ".github/workflows/ci.yml",
    "scripts/ci-plan.ts",
    "scripts/test-windows-pe.ps1",
    "some-new-directory/file",
  ])("runs everything for %s, even beside documentation", (path) => {
    expect(planForPaths(["docs/TESTING.md", path])).toEqual(all);
  });

  it("runs everything when the change could not be read", () => {
    expect(planForPaths([])).toEqual(all);
  });

  it("leaves the macOS job of a pull request to the merge", () => {
    for (const path of ["src-tauri/src/lib.rs", "src/App.tsx", "bun.lock"]) {
      expect(planForPullRequest([path])).toEqual({ ...planForPaths([path]), macos: false });
      expect(planAfterPassingPullRequest([path])).toEqual({ ...none, macos: true });
    }
    expect(planAfterPassingPullRequest(["docs/TESTING.md"])).toEqual(none);
  });

  it("refreshes main's caches when their inputs change", () => {
    expect(changesCacheInputs(["src-tauri/Cargo.lock"])).toBe(true);
    expect(changesCacheInputs([".github/workflows/ci.yml"])).toBe(true);
    expect(changesCacheInputs(["src-tauri/src/lib.rs", "src/App.tsx"])).toBe(false);
  });

  it("makes Required CI wait for every other job", () => {
    const workflow = parse(readFileSync(".github/workflows/ci.yml", "utf8")) as {
      jobs: Record<string, { needs?: string[] }>;
    };
    const { "merge-gate": gate, ...others } = workflow.jobs;
    expect([...(gate.needs ?? [])].sort()).toEqual(Object.keys(others).sort());
  });
});
