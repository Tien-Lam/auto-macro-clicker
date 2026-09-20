import { readdir, readFile } from "node:fs/promises";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const fullCommitSha = /^[0-9a-f]{40}$/;
const immutableContainerReference =
  /^docker:\/\/[^\s@]+@sha256:[0-9a-f]{64}$/;

export interface MutableActionReference {
  file: string;
  line: number;
  reference: string;
}

export function findMutableActionReferences(
  source: string,
  file: string,
): MutableActionReference[] {
  const findings: MutableActionReference[] = [];

  for (const [index, line] of source.split(/\r?\n/).entries()) {
    const match = line.match(
      /^\s*(?:-\s*)?uses:\s*["']?([^\s"'#]+)["']?(?:\s+#.*)?$/,
    );
    if (!match) {
      continue;
    }

    const reference = match[1];
    if (reference.startsWith("./")) {
      continue;
    }

    if (reference.startsWith("docker://")) {
      if (!immutableContainerReference.test(reference)) {
        findings.push({ file, line: index + 1, reference });
      }
      continue;
    }

    const separator = reference.lastIndexOf("@");
    const revision = separator >= 0 ? reference.slice(separator + 1) : "";
    if (separator <= 0 || !fullCommitSha.test(revision)) {
      findings.push({ file, line: index + 1, reference });
    }
  }

  return findings;
}

async function main(): Promise<void> {
  const repositoryRoot = resolve(
    dirname(fileURLToPath(import.meta.url)),
    "..",
  );
  const workflowDirectory = resolve(repositoryRoot, ".github/workflows");
  const workflowFiles = (await readdir(workflowDirectory))
    .filter((file) => /\.ya?ml$/.test(file))
    .sort();

  const findings = (
    await Promise.all(
      workflowFiles.map(async (file) => {
        const relativePath = `.github/workflows/${file}`;
        const source = await readFile(resolve(workflowDirectory, file), "utf8");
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
    `GitHub Actions pins: ${workflowFiles.length} workflow file(s) passed`,
  );
}

if (
  process.argv[1] &&
  resolve(process.argv[1]) === fileURLToPath(import.meta.url)
) {
  await main();
}
