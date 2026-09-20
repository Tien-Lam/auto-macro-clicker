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

function parseActionReferences(source: string): string[] {
  return collectActionReferences(parse(source) as unknown);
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

  for (const reference of parseActionReferences(source)) {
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

async function firstExistingFile(
  candidates: string[],
): Promise<string | undefined> {
  for (const candidate of candidates) {
    try {
      await readFile(candidate, "utf8");
      return candidate;
    } catch (error) {
      if (
        typeof error === "object" &&
        error !== null &&
        "code" in error &&
        error.code === "ENOENT"
      ) {
        continue;
      }
      throw error;
    }
  }
  return undefined;
}

export async function findActionDefinitionFiles(
  repositoryRoot: string,
): Promise<string[]> {
  const workflowDirectory = resolve(repositoryRoot, ".github/workflows");
  const workflowFiles = (await readdir(workflowDirectory))
    .filter((file) => /\.ya?ml$/.test(file))
    .map((file) => resolve(workflowDirectory, file));
  const definitions = new Set<string>();
  const pending = [...workflowFiles];

  while (pending.length > 0) {
    const file = pending.pop();
    if (!file || definitions.has(file)) {
      continue;
    }
    definitions.add(file);

    const source = await readFile(file, "utf8");
    for (const reference of parseActionReferences(source)) {
      if (!reference.startsWith("./")) {
        continue;
      }

      const localPath = resolve(repositoryRoot, reference.slice(2));
      const relativePath = relative(repositoryRoot, localPath);
      if (relativePath.startsWith(`..${sep}`) || relativePath === "..") {
        throw new Error(`${file}: local action reference escapes the repository: ${reference}`);
      }

      const candidates = /\.ya?ml$/.test(localPath)
        ? [localPath]
        : [resolve(localPath, "action.yml"), resolve(localPath, "action.yaml")];
      const definition = await firstExistingFile(candidates);
      if (!definition) {
        throw new Error(`${file}: local action definition not found: ${reference}`);
      }
      pending.push(definition);
    }
  }

  return [...definitions].sort();
}

async function main(): Promise<void> {
  const repositoryRoot = resolve(
    dirname(fileURLToPath(import.meta.url)),
    "..",
  );
  let definitionFiles: string[];
  try {
    definitionFiles = await findActionDefinitionFiles(repositoryRoot);
  } catch (error) {
    console.error(
      `GitHub Actions pin scan failed: ${error instanceof Error ? error.message : String(error)}`,
    );
    process.exitCode = 1;
    return;
  }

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
