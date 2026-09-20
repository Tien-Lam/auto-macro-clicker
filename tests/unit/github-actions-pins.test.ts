import { mkdtemp, mkdir, readFile, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import {
  findActionDefinitionFiles,
  findMutableActionReferences,
} from "../../scripts/check-github-actions-pins";

describe("GitHub Actions pin policy", () => {
  it("accepts full commit pins, local actions, and immutable containers", () => {
    const source = `
steps:
  - uses: actions/checkout@d23441a48e516b6c34aea4fa41551a30e30af803 # v6.1.0
  - uses: "./.github/actions/local"
  - uses: docker://alpine@sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa
`;

    expect(findMutableActionReferences(source, "workflow.yml")).toEqual([]);
  });

  it("rejects tags, branches, short SHAs, missing revisions, and mutable containers", () => {
    const source = `
steps:
  - uses: actions/checkout@v6
  - uses: owner/action@main
  - uses: owner/action@0123456
  - uses: owner/action
  - uses: docker://alpine:latest
`;

    expect(findMutableActionReferences(source, "workflow.yml")).toEqual([
      { file: "workflow.yml", line: 3, reference: "actions/checkout@v6" },
      { file: "workflow.yml", line: 4, reference: "owner/action@main" },
      { file: "workflow.yml", line: 5, reference: "owner/action@0123456" },
      { file: "workflow.yml", line: 6, reference: "owner/action" },
      { file: "workflow.yml", line: 7, reference: "docker://alpine:latest" },
    ]);
  });

  it("rejects mutable references in alternate valid YAML forms", () => {
    const source = `
jobs:
  spaced:
    steps:
      - uses : actions/checkout@v6
  flow:
    steps:
      - { name: Flow step, uses: owner/flow-action@main }
  quoted:
    steps:
      - "uses": owner/quoted-action@stable
  reusable:
    uses: owner/repository/.github/workflows/reusable.yml@main
`;

    expect(findMutableActionReferences(source, "workflow.yml")).toEqual([
      { file: "workflow.yml", line: 5, reference: "actions/checkout@v6" },
      { file: "workflow.yml", line: 8, reference: "owner/flow-action@main" },
      {
        file: "workflow.yml",
        line: 11,
        reference: "owner/quoted-action@stable",
      },
      {
        file: "workflow.yml",
        line: 13,
        reference: "owner/repository/.github/workflows/reusable.yml@main",
      },
    ]);
  });

  it("fails closed when an action definition is malformed YAML", () => {
    expect(() =>
      findMutableActionReferences("steps: [", "workflow.yml"),
    ).toThrow();
  });

  it("follows referenced local actions outside the conventional actions directory", async () => {
    const repositoryRoot = await mkdtemp(join(tmpdir(), "action-pins-"));
    try {
      const workflowDirectory = join(repositoryRoot, ".github", "workflows");
      const localActionDirectory = join(repositoryRoot, "tools", "example");
      await mkdir(workflowDirectory, { recursive: true });
      await mkdir(localActionDirectory, { recursive: true });
      await writeFile(
        join(workflowDirectory, "ci.yml"),
        "jobs:\n  test:\n    steps:\n      - uses: ./tools/example\n",
      );
      await writeFile(
        join(localActionDirectory, "action.yml"),
        "runs:\n  using: composite\n  steps:\n    - uses: owner/action@main\n",
      );

      const files = await findActionDefinitionFiles(repositoryRoot);
      expect(files).toEqual([
        join(repositoryRoot, ".github", "workflows", "ci.yml"),
        join(repositoryRoot, "tools", "example", "action.yml"),
      ]);
      const localSource = await readFile(files[1], "utf8");
      expect(findMutableActionReferences(localSource, "tools/example/action.yml"))
        .toEqual([
          {
            file: "tools/example/action.yml",
            line: 4,
            reference: "owner/action@main",
          },
        ]);
    } finally {
      await rm(repositoryRoot, { recursive: true, force: true });
    }
  });
});
