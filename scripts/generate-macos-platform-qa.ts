import { mkdir } from "node:fs/promises";
import { dirname, resolve } from "node:path";

type EvidenceType = "automated" | "simulated" | "manual" | "liveManual";
type MatrixRow = {
  id: string;
  area: string;
  evidenceType: EvidenceType;
  result: "automatedCovered" | "unverified";
  sourcePaths: string[];
  command?: string;
  finalIssue?: "TIE-180" | "TIE-262" | "TIE-263";
};
type MatrixDefinition = {
  schemaVersion: 1;
  platform: "macos";
  supportClaims: Record<string, { enabled: boolean; reason: string }>;
  rows: MatrixRow[];
};

const repositoryRoot = resolve(import.meta.dir, "..");
const definitionPath = resolve(repositoryRoot, "tests/fixtures/macos-platform-qa-cases.json");
const outputPath = resolve(repositoryRoot, "test-results/macos-platform-qa/matrix.json");

async function sha256(bytes: Uint8Array): Promise<string> {
  const digest = await crypto.subtle.digest("SHA-256", bytes);
  return Array.from(new Uint8Array(digest), (byte) => byte.toString(16).padStart(2, "0")).join("");
}

const definitionBytes = new Uint8Array(await Bun.file(definitionPath).arrayBuffer());
const definition = JSON.parse(new TextDecoder().decode(definitionBytes)) as MatrixDefinition;
if (
  definition.schemaVersion !== 1 ||
  definition.platform !== "macos" ||
  !definition.supportClaims ||
  typeof definition.supportClaims !== "object" ||
  !Array.isArray(definition.rows)
) {
  throw new Error("macOS platform-QA definition has an unsupported shape");
}
const supportClaims = Object.entries(definition.supportClaims);
if (supportClaims.length === 0) throw new Error("platform-QA definition has no support claims");
for (const [name, claim] of supportClaims) {
  if (
    !claim ||
    typeof claim.enabled !== "boolean" ||
    claim.enabled ||
    typeof claim.reason !== "string" ||
    claim.reason.trim() === ""
  ) {
    throw new Error(`platform support claim '${name}' must be disabled with a reason`);
  }
}

const seen = new Set<string>();
const sourceDigests: Record<string, string> = {};
const evidenceTypes = new Set<EvidenceType>(["automated", "simulated", "manual", "liveManual"]);
const resultTypes = new Set<MatrixRow["result"]>(["automatedCovered", "unverified"]);
const finalIssues = new Set<NonNullable<MatrixRow["finalIssue"]>>(["TIE-180", "TIE-262", "TIE-263"]);
for (const row of definition.rows) {
  if (
    !row ||
    typeof row.id !== "string" ||
    row.id.trim() === "" ||
    typeof row.area !== "string" ||
    row.area.trim() === "" ||
    !evidenceTypes.has(row.evidenceType) ||
    !resultTypes.has(row.result) ||
    !Array.isArray(row.sourcePaths) ||
    row.sourcePaths.length === 0 ||
    row.sourcePaths.some((sourcePath) => typeof sourcePath !== "string" || sourcePath.trim() === "")
  ) {
    throw new Error("macOS platform-QA row has an unsupported shape");
  }
  if (seen.has(row.id)) throw new Error(`duplicate platform-QA row '${row.id}'`);
  seen.add(row.id);
  const isAutomated = row.evidenceType === "automated" || row.evidenceType === "simulated";
  if (isAutomated !== (row.result === "automatedCovered")) {
    throw new Error(`row '${row.id}' has an evidence/result mismatch`);
  }
  if (!isAutomated && (row.result !== "unverified" || !row.finalIssue)) {
    throw new Error(`manual row '${row.id}' must remain unverified and owned by a final issue`);
  }
  if (isAutomated && (typeof row.command !== "string" || row.command.trim() === "")) {
    throw new Error(`automated row '${row.id}' must name its deterministic command`);
  }
  if (isAutomated && row.finalIssue) {
    throw new Error(`automated row '${row.id}' cannot claim ownership by a deferred final issue`);
  }
  if (!isAutomated && !finalIssues.has(row.finalIssue!)) {
    throw new Error(`manual row '${row.id}' has an unknown final issue`);
  }
  for (const sourcePath of row.sourcePaths) {
    if (sourcePath.startsWith("/") || sourcePath.includes("..")) {
      throw new Error(`row '${row.id}' uses an unsafe source path`);
    }
    if (!(sourcePath in sourceDigests)) {
      const file = Bun.file(resolve(repositoryRoot, sourcePath));
      if (!(await file.exists())) throw new Error(`row '${row.id}' source is missing: ${sourcePath}`);
      sourceDigests[sourcePath] = await sha256(new Uint8Array(await file.arrayBuffer()));
    }
  }
}

for (const required of ["display", "permission", "target", "lifecycle"]) {
  if (!definition.rows.some((row) => row.area === required && row.result === "automatedCovered")) {
    throw new Error(`matrix lacks deterministic ${required} coverage`);
  }
  if (!definition.rows.some((row) => row.area === required && row.result === "unverified")) {
    throw new Error(`matrix lacks an explicit unverified live ${required} outcome`);
  }
}

const commitResult = Bun.spawnSync(["git", "rev-parse", "HEAD"], { cwd: repositoryRoot });
if (commitResult.exitCode !== 0) throw new Error("unable to resolve the matrix source commit");
const generated = {
  ...definition,
  generatedAt: new Date().toISOString(),
  sourceCommit: commitResult.stdout.toString().trim(),
  definitionSha256: await sha256(definitionBytes),
  sourceDigests,
  resultSemantics: {
    automatedCovered: "A deterministic source and Required CI command exist; consult CI for the run result.",
    unverified: "No live or human result has been supplied; this row cannot enable a support claim."
  }
};

if (!process.argv.includes("--check")) {
  await mkdir(dirname(outputPath), { recursive: true });
  await Bun.write(outputPath, `${JSON.stringify(generated, null, 2)}\n`);
  console.log(`Generated ${outputPath}`);
} else {
  console.log(`Validated ${definitionPath}`);
}
