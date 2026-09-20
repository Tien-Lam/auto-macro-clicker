import { readdir, readFile } from "node:fs/promises";
import { dirname, relative, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";
import { parse } from "yaml";

const fullCommitSha = /^[0-9a-f]{40}$/;
const immutableContainerReference =
  /^docker:\/\/[^\s@]+@sha256:[0-9a-f]{64}$/;

export interface MutableActionReference {
  file: string;
  line: number;
  reference: string;
}

function collectActionReferences(value: unknown): string[] {
  const references: string[] = [];
  const visited = new WeakSet<object>();

  function visit(current: unknown): void {
    if (typeof current !== "object" || current === null) {
      return;
    }
    if (visited.has(current)) {
      return;
    }
    visited.add(current);

    if (Array.isArray(current)) {
      for (const item of current) {
        visit(item);
      }
      return;
    }

    for (const [key, child] of Object.entries(current)) {
      if (key === "uses" && typeof child === "string") {
        references.push(child);
      }
      visit(child);
    }
  }

  visit(value);
  return references;
}

function referenceLine(source: string, reference: string): number {
  const escapedReference = reference.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const scalar = new RegExp(
    `(?:^|[\\s"'\\[,{])${escapedReference}(?=$|[\\s"'#\\]},])`,
  );
  const index = source
    .split(/\r?\n/)
    .findIndex((line) => scalar.test(line));
  return index >= 0 ? index + 1 : 1;
}

export function findMutableActionReferences(
  source: string,
  file: string,
): MutableActionReference[] {
  const findings: MutableActionReference[] = [];
  const document = parse(source) as unknown;

  for (const reference of collectActionReferences(document)) {
    const line = referenceLine(source, reference);
    if (reference.startsWith("./")) {
      continue;
    }

    if (reference.startsWith("docker://")) {
      if (!immutableContainerReference.test(reference)) {
        findings.push({ file, line, reference });
      }
      continue;
    }

    const separator = reference.lastIndexOf("@");
    const revision = separator >= 0 ? reference.slice(separator + 1) : "";
    if (separator <= 0 || !fullCommitSha.test(revision)) {
      findings.push({ file, line, reference });
    }
  }

  return findings;
}

async function findCompositeActionManifests(
  directory: string,
): Promise<string[]> {
  let entries;
  try {
    entries = await readdir(directory, { withFileTypes: true });
  } catch (error) {
    if (
      typeof error === "object" &&
      error !== null &&
      "code" in error &&
      error.code === "ENOENT"
    ) {
      return [];
    }
    throw error;
  }

  const files: string[] = [];
  for (const entry of entries) {
    const path = resolve(directory, entry.name);
    if (entry.isDirectory()) {
      files.push(...(await findCompositeActionManifests(path)));
    } else if (/^action\.ya?ml$/.test(entry.name)) {
      files.push(path);
    }
  }
  return files;
}

async function main(): Promise<void> {
  const repositoryRoot = resolve(
    dirname(fileURLToPath(import.meta.url)),
    "..",
  );
  const workflowDirectory = resolve(repositoryRoot, ".github/workflows");
  const workflowFiles = (await readdir(workflowDirectory))
    .filter((file) => /\.ya?ml$/.test(file))
    .map((file) => resolve(workflowDirectory, file));
  const definitionFiles = [
    ...workflowFiles,
    ...(await findCompositeActionManifests(
      resolve(repositoryRoot, ".github/actions"),
    )),
  ].sort();

  const findings = (
    await Promise.all(
      definitionFiles.map(async (file) => {
        const relativePath = relative(repositoryRoot, file).split(sep).join("/");
        const source = await readFile(file, "utf8");
        return findMutableActionReferences(source, relativePath);
      }),
    )
  ).flat();

  if (findings.length > 0) {
    for (const finding of findings) {
      console.error(
        `${finding.file}:${finding.line}: external action reference must use a full commit SHA: ${finding.reference}`,
      );
    }
    process.exitCode = 1;
    return;
  }

  console.log(
    `GitHub Actions pins: ${definitionFiles.length} workflow/action definition file(s) passed`,
  );
}

if (
  process.argv[1] &&
  resolve(process.argv[1]) === fileURLToPath(import.meta.url)
) {
  await main();
}
