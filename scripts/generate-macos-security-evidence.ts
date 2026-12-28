import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdirSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

type PolicyDependency = {
  name: string;
  version: string;
  license: string;
  repository: string;
  rustVersion: string;
  hasBuildScript: boolean;
};

type PolicyAdvisory = {
  id: string;
  package: string;
  version: string;
  kind: string;
  targetReachable: boolean;
  disposition: string;
};

type Policy = {
  schemaVersion: 1;
  target: "aarch64-apple-darwin";
  directMacDependencies: PolicyDependency[];
  advisories: PolicyAdvisory[];
  allowedSystemLibraryPrefixes: string[];
  licensePolicy: {
    allowedExpressions: string[];
    sourceNoticeExpressions: string[];
    finalLegalApprovalIssue: "TIE-265";
  };
  privacy: {
    telemetryEnabled: false;
    crashReportingEnabled: false;
    recordingsRemainLocal: true;
    sensitiveFieldsExcludedFromDiagnostics: string[];
  };
};

type CargoTarget = { kind: string[] };
type CargoPackage = {
  id: string;
  name: string;
  version: string;
  license: string | null;
  repository: string | null;
  rust_version: string | null;
  targets: CargoTarget[];
};
type CargoNode = { id: string };
type CargoMetadata = {
  packages: CargoPackage[];
  resolve: { root: string; nodes: CargoNode[] };
};

type CargoAuditEntry = {
  kind: string;
  package: { name: string; version: string };
  advisory: { id: string };
};
type CargoAudit = {
  vulnerabilities: { found: boolean; count: number; list: Omit<CargoAuditEntry, "kind">[] };
  warnings: Record<string, CargoAuditEntry[]>;
};

/**
 * The vulnerabilities that still block. One that is reviewed for its exact version
 * does not, but only while its package stays out of the app.
 */
export function blockingVulnerabilities(
  audit: CargoAudit,
  advisories: PolicyAdvisory[],
  isReachable: (entry: { name: string; version: string }) => boolean,
): string[] {
  const { found, count, list } = audit.vulnerabilities;
  if (count !== list.length || found !== list.length > 0) fail("cargo audit gave an inconsistent vulnerability list");
  return list
    .filter((entry) => isReachable(entry.package) || !advisories.some((reviewed) =>
      reviewed.kind === "vulnerability" && !reviewed.targetReachable && reviewed.id === entry.advisory.id &&
      reviewed.package === entry.package.name && reviewed.version === entry.package.version))
    .map((entry) => `${entry.advisory.id} in ${entry.package.name} ${entry.package.version}`);
}

const repositoryRoot = resolve(dirname(fileURLToPath(import.meta.url)), "..");

function fail(message: string): never {
  throw new Error(message);
}

function argument(name: string): string {
  const index = process.argv.indexOf(name);
  if (index < 0 || !process.argv[index + 1]) fail(`missing required ${name} argument`);
  return resolve(process.argv[index + 1]);
}

function sha256(bytes: Uint8Array | string): string {
  return createHash("sha256").update(bytes).digest("hex");
}

function run(program: string, args: string[], purpose: string): string {
  const result = spawnSync(program, args, {
    cwd: repositoryRoot,
    encoding: "utf8",
    maxBuffer: 64 * 1024 * 1024,
    env: { ...process.env, LC_ALL: "C", LANG: "C" },
  });
  if (result.error) fail(`${purpose} could not start: ${result.error.message}`);
  if (result.status !== 0) {
    fail(`${purpose} failed with exit ${String(result.status)}\n${result.stdout ?? ""}\n${result.stderr ?? ""}`.trim());
  }
  return result.stdout;
}

function readJson<T>(path: string): T {
  try {
    return JSON.parse(readFileSync(path, "utf8")) as T;
  } catch (error) {
    fail(`could not parse ${path}: ${(error as Error).message}`);
  }
}

function validatePolicy(policy: Policy): void {
  if (
    policy.schemaVersion !== 1 ||
    policy.target !== "aarch64-apple-darwin" ||
    !Array.isArray(policy.directMacDependencies) ||
    policy.directMacDependencies.length === 0 ||
    !Array.isArray(policy.advisories) ||
    !Array.isArray(policy.allowedSystemLibraryPrefixes) ||
    policy.allowedSystemLibraryPrefixes.length === 0 ||
    !Array.isArray(policy.licensePolicy.allowedExpressions) ||
    policy.licensePolicy.allowedExpressions.length === 0 ||
    !Array.isArray(policy.licensePolicy.sourceNoticeExpressions) ||
    policy.licensePolicy.finalLegalApprovalIssue !== "TIE-265"
  ) {
    fail("macOS security policy has an unsupported shape");
  }
  if (
    policy.privacy.telemetryEnabled !== false ||
    policy.privacy.crashReportingEnabled !== false ||
    policy.privacy.recordingsRemainLocal !== true ||
    policy.privacy.sensitiveFieldsExcludedFromDiagnostics.length !== 4
  ) {
    fail("macOS privacy policy was weakened");
  }
  for (const advisory of policy.advisories) {
    if (!/^RUSTSEC-\d{4}-\d{4}$/.test(advisory.id) || !advisory.package || !advisory.version || !advisory.kind || !advisory.disposition) {
      fail("macOS advisory disposition is incomplete");
    }
  }
  if (new Set(policy.licensePolicy.allowedExpressions).size !== policy.licensePolicy.allowedExpressions.length) {
    fail("macOS license allowlist contains duplicates");
  }
  for (const expression of policy.licensePolicy.sourceNoticeExpressions) {
    if (!policy.licensePolicy.allowedExpressions.includes(expression)) {
      fail(`source-notice license '${expression}' is not in the reviewed allowlist`);
    }
  }
}

export function isAllowedProductionDiagnostic(path: string, diagnostic: string): boolean {
  if (/^eprintln!\("[^"{}]*"\);$/.test(diagnostic)) return true;
  return path === resolve(repositoryRoot, "src-tauri/src/main.rs") &&
    diagnostic === 'println!("{}", auto_macro_clicker_lib::build_identity_json());';
}

/**
 * Leaves out top-level `#[cfg(test)] mod … { … }` blocks, also when limited to one
 * platform. They are never compiled into the app. Only the exact rustfmt layout
 * counts and a block ends at the first unindented `}`, so anything unusual stays in
 * the check.
 */
export function withoutTestModules(rustSource: string): string {
  return rustSource.replace(/^#\[cfg\((?:test|all\(test, (?:windows|target_os = "\w+")\))\)\]\nmod \w+ \{\n(?:(?!\}).*\n)*\}$/gm, "");
}

function validateProductionDiagnostics(): string[] {
  const sourceFiles = (root: string, extensions: Set<string>): string[] => {
    const files: string[] = [];
    const visit = (directory: string): void => {
      for (const entry of readdirSync(directory, { withFileTypes: true })) {
        const path = resolve(directory, entry.name);
        if (entry.isDirectory()) visit(path);
        else if (entry.isFile() && extensions.has(entry.name.slice(entry.name.lastIndexOf(".")))) files.push(path);
      }
    };
    visit(root);
    return files.sort();
  };

  const diagnostics: string[] = [];
  for (const path of sourceFiles(resolve(repositoryRoot, "src-tauri/src"), new Set([".rs"]))) {
    for (const line of withoutTestModules(readFileSync(path, "utf8")).split("\n")) {
      if (!/\b(?:e?println|dbg)!/.test(line)) continue;
      const diagnostic = line.trim();
      if (!isAllowedProductionDiagnostic(path, diagnostic)) {
        fail(`production diagnostic may expose runtime data: ${diagnostic}`);
      }
      diagnostics.push(diagnostic);
    }
  }
  if (diagnostics.length === 0) fail("expected safety-category diagnostics are missing");
  for (const path of sourceFiles(resolve(repositoryRoot, "src"), new Set([".ts", ".tsx"]))) {
    for (const line of readFileSync(path, "utf8").split("\n")) {
      if (/\bconsole\.(?:debug|error|info|log|warn)\s*\(/.test(line)) {
        fail(`renderer production logging is forbidden: ${line.trim()}`);
      }
    }
  }

  const tracked = run("git", ["ls-files"], "enumerate tracked files").trim().split("\n").filter(Boolean);
  const privateMaterial = tracked.filter((path) =>
    /(?:^|\/)(?:AuthKey_.+\.p8|[^/]+\.(?:p12|pfx|cer|crt|pem|key|p8|mobileprovision|provisionprofile))$/i.test(path),
  );
  if (privateMaterial.length > 0) fail(`tracked credential material is forbidden: ${privateMaterial.join(", ")}`);

  const packageManifest = readFileSync(resolve(repositoryRoot, "package.json"), "utf8").toLowerCase();
  const cargoManifest = readFileSync(resolve(repositoryRoot, "src-tauri/Cargo.toml"), "utf8").toLowerCase();
  for (const forbidden of ["sentry", "bugsnag", "crashlytics", "datadog", "newrelic", "opentelemetry", "segment-analytics", "amplitude-js"]) {
    if (packageManifest.includes(forbidden) || cargoManifest.includes(forbidden)) {
      fail(`telemetry or crash-reporting dependency '${forbidden}' is forbidden`);
    }
  }
  return diagnostics;
}

export function generateMacosSecurityEvidence(): void {
  const cargoAuditPath = argument("--cargo-audit");
  const bunAuditPath = argument("--bun-audit");
  const outputPath = argument("--output");
  const policyPath = resolve(repositoryRoot, "tests/fixtures/macos-security-policy.json");
  const policyBytes = readFileSync(policyPath);
  const policy = JSON.parse(policyBytes.toString("utf8")) as Policy;
  validatePolicy(policy);

  const metadata = JSON.parse(
    run(
      "cargo",
      ["metadata", "--locked", "--manifest-path", "src-tauri/Cargo.toml", "--filter-platform", policy.target, "--format-version", "1"],
      "resolve the locked macOS dependency graph",
    ),
  ) as CargoMetadata;
  const reachableIds = new Set(metadata.resolve.nodes.map((node) => node.id));
  const reachable = metadata.packages.filter((entry) => reachableIds.has(entry.id));

  for (const expected of policy.directMacDependencies) {
    const matching = reachable.filter((entry) => entry.name === expected.name);
    if (matching.length !== 1) {
      fail(`required macOS dependency '${expected.name}' must resolve to exactly one reviewed version`);
    }
    const [actual] = matching;
    const hasBuildScript = actual.targets.some((target) => target.kind.includes("custom-build"));
    if (
      actual.version !== expected.version ||
      actual.license !== expected.license ||
      actual.repository !== expected.repository ||
      actual.rust_version !== expected.rustVersion ||
      hasBuildScript !== expected.hasBuildScript
    ) {
      fail(`macOS dependency review is stale for '${expected.name}'`);
    }
  }
  const dependencyLicenseFailures = reachable.filter((entry) => entry.id !== metadata.resolve.root && !entry.license);
  if (dependencyLicenseFailures.length > 0) {
    fail(`reachable dependencies lack license metadata: ${dependencyLicenseFailures.map((entry) => entry.name).join(", ")}`);
  }
  const unreviewedLicenseExpressions = reachable
    .filter((entry) => entry.id !== metadata.resolve.root)
    .map((entry) => entry.license!)
    .filter((license) => !policy.licensePolicy.allowedExpressions.includes(license));
  if (unreviewedLicenseExpressions.length > 0) {
    fail(`reachable dependencies use unreviewed license expressions: ${[...new Set(unreviewedLicenseExpressions)].sort().join(", ")}`);
  }
  for (const expression of policy.licensePolicy.sourceNoticeExpressions) {
    if (!reachable.some((entry) => entry.id !== metadata.resolve.root && entry.license === expression)) {
      fail(`source-notice license '${expression}' disappeared and must be re-triaged`);
    }
  }

  const cargoAuditBytes = readFileSync(cargoAuditPath);
  const cargoAudit = readJson<CargoAudit>(cargoAuditPath);
  const isReachable = ({ name, version }: { name: string; version: string }) =>
    reachable.some((entry) => entry.name === name && entry.version === version);
  const blocking = blockingVulnerabilities(cargoAudit, policy.advisories, isReachable);
  if (blocking.length > 0) fail(`cargo audit found a vulnerability in the locked dependency set: ${blocking.join(", ")}`);
  const warnings = Object.values(cargoAudit.warnings ?? {}).flat();
  const policyById = new Map(policy.advisories.map((entry) => [entry.id, entry]));
  if (policyById.size !== policy.advisories.length) fail("duplicate advisory disposition in macOS security policy");
  for (const warning of warnings) {
    const expected = policyById.get(warning.advisory.id);
    if (!expected) fail(`cargo audit warning lacks a reviewed disposition: ${warning.advisory.id}`);
    const targetReachable = isReachable(warning.package);
    if (
      warning.kind !== expected.kind ||
      warning.package.name !== expected.package ||
      warning.package.version !== expected.version ||
      targetReachable !== expected.targetReachable
    ) {
      fail(`advisory review is stale for ${warning.advisory.id}`);
    }
  }
  const observedAdvisories = new Set([...warnings, ...cargoAudit.vulnerabilities.list].map((entry) => entry.advisory.id));
  for (const expected of policy.advisories) {
    if (!observedAdvisories.has(expected.id)) fail(`reviewed advisory disappeared and must be re-triaged: ${expected.id}`);
  }

  const bunAuditBytes = readFileSync(bunAuditPath);
  const bunAudit = readJson<Record<string, unknown>>(bunAuditPath);
  if (Object.keys(bunAudit).length !== 0) fail("bun audit found an advisory in the locked renderer/tooling graph");
  const diagnostics = validateProductionDiagnostics();
  const sourceCommit = run("git", ["rev-parse", "HEAD"], "resolve source commit").trim();
  if (!/^[0-9a-f]{40}$/.test(sourceCommit)) fail("source commit is not exact");
  if (run("git", ["status", "--porcelain", "--untracked-files=all"], "verify clean source").trim()) {
    fail("security evidence requires a clean source tree");
  }

  const buildScripts = reachable
    .filter((entry) => entry.targets.some((target) => target.kind.includes("custom-build")))
    .map((entry) => `${entry.name}@${entry.version}`)
    .sort();
  const licenses = reachable
    .filter((entry) => entry.id !== metadata.resolve.root)
    .map((entry) => ({ name: entry.name, version: entry.version, license: entry.license }))
    .sort((left, right) => left.name.localeCompare(right.name) || left.version.localeCompare(right.version));
  const evidence = {
    schemaVersion: 1,
    evidenceType: "automatedSecurityReview",
    sourceCommit,
    target: policy.target,
    policySha256: sha256(policyBytes),
    dependencyGraph: {
      reachablePackageCount: reachable.length,
      directMacDependencies: policy.directMacDependencies,
      buildScripts,
      licenses,
      licensePolicy: policy.licensePolicy,
    },
    advisories: policy.advisories,
    audits: {
      cargoVulnerabilityCount: cargoAudit.vulnerabilities.count,
      bunAdvisoryCount: 0,
      cargoAuditSha256: sha256(cargoAuditBytes),
      bunAuditSha256: sha256(bunAuditBytes),
    },
    privacy: {
      ...policy.privacy,
      staticSafetyDiagnostics: diagnostics,
      credentialMaterialTracked: false,
    },
    supportClaims: {
      macosSupported: false,
      developerIdSigned: false,
      notarized: false,
      livePrivacyObserved: false,
      releaseEligible: false,
    },
    finalPhaseIssue: "TIE-265",
  };
  mkdirSync(dirname(outputPath), { recursive: true });
  writeFileSync(outputPath, `${JSON.stringify(evidence, null, 2)}\n`, { mode: 0o600 });
  process.stdout.write(`Generated macOS security evidence for ${sourceCommit}.\n`);
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    generateMacosSecurityEvidence();
  } catch (error) {
    process.stderr.write(`macOS security evidence refused: ${(error as Error).message}\n`);
    process.exitCode = 1;
  }
}
