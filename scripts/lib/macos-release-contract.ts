import { createHash } from "node:crypto";
import { basename, relative, resolve, sep } from "node:path";

export const MACOS_RELEASE_POLICY = {
  bundleIdentifier: "com.automacroclicker.desktop",
  minimumSystemVersion: "14.0",
  releaseArchitecture: "arm64",
  entitlementsPath: "macos/Entitlements.plist",
  iconPath: "icons/icon.icns",
  finalPhaseIssue: "TIE-265",
  capabilityGate: "macos-final-candidate",
} as const;

export type IdentityClass = "unsigned" | "adHoc" | "development" | "developerId";
export type EvidenceType = "simulated" | "unsignedFixture" | "adHocFixture" | "credentialedLive";
export type FixtureOutcome =
  | "simulatedAccepted"
  | "rejected"
  | "timedOut"
  | "malformedResponse"
  | "artifactMismatch"
  | "missingTicket"
  | "cachedResultRefused";

export interface ReleaseCommand {
  program: string;
  args: string[];
  redactedArgs: string[];
  purpose: string;
}

export interface ReleaseCommandContext {
  appPath: string;
  dmgPath: string;
  entitlementsPath: string;
  identity: string;
  keychainProfile: string;
  keychainPath?: string;
  nestedCodePaths: string[];
}

export interface NotaryFixtureCase {
  id: string;
  evidenceType: "simulated";
  response: unknown;
  submittedArtifactSha256: string;
  verifiedArtifactSha256: string;
  responseSource: "currentProcess" | "cache";
  timedOut?: boolean;
  stapleValidated?: boolean;
  expectedOutcome: FixtureOutcome;
}

export interface FixtureEvaluation {
  id: string;
  outcome: FixtureOutcome;
  evidenceType: "simulated";
  candidateReadyForFinalValidation: false;
  releaseEligible: false;
  finalPhaseIssue: "TIE-265";
}

export interface CredentialedCandidateEvidence {
  schemaVersion: 1;
  evidenceType: "credentialedLive";
  sourceCommit: string;
  sourceTreeClean: boolean;
  bundleIdentifier: string;
  minimumSystemVersion: string;
  architectures: string[];
  identityClass: IdentityClass;
  expectedTeamIdentifier: string;
  observedTeamIdentifier: string;
  hardenedRuntime: boolean;
  entitlements: string[];
  nestedCodeVerified: boolean;
  designatedRequirementVerified: boolean;
  systemLibrariesOnly: boolean;
  privateMaterialBundled: boolean;
  checksumVerified: boolean;
  notaryResponseSource: "currentProcess" | "cache";
  notaryStatus: string;
  notarySubmissionId: string;
  submittedArtifactSha256: string;
  verifiedArtifactSha256: string;
  stapledArtifactSha256: string;
  copiedArtifactSha256: string;
  checksumArtifactSha256: string;
  stapleValidated: boolean;
  gatekeeperAccepted: boolean;
  secretsLeaked: boolean;
}

export interface CredentialedEvaluation {
  candidateReadyForFinalValidation: boolean;
  releaseEligible: false;
  finalPhaseIssue: "TIE-265";
  failures: string[];
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function stringArray(value: unknown): string[] | null {
  return Array.isArray(value) && value.every((entry) => typeof entry === "string")
    ? value
    : null;
}

export function sha256(bytes: Uint8Array | string): string {
  return createHash("sha256").update(bytes).digest("hex");
}

export function validateIcns(bytes: Uint8Array): string[] {
  const buffer = Buffer.from(bytes);
  if (buffer.length < 8 || buffer.toString("ascii", 0, 4) !== "icns") {
    throw new Error("macOS icon must be an ICNS container");
  }
  if (buffer.readUInt32BE(4) !== buffer.length) {
    throw new Error("ICNS container length does not match its bytes");
  }

  const chunks: string[] = [];
  let offset = 8;
  while (offset < buffer.length) {
    if (offset + 8 > buffer.length) throw new Error("ICNS chunk header is truncated");
    const kind = buffer.toString("ascii", offset, offset + 4);
    const length = buffer.readUInt32BE(offset + 4);
    if (length < 8 || offset + length > buffer.length) {
      throw new Error(`ICNS chunk '${kind}' has an invalid length`);
    }
    chunks.push(kind);
    offset += length;
  }

  for (const required of ["ic07", "ic08", "ic09", "ic10"]) {
    if (!chunks.includes(required)) throw new Error(`ICNS container lacks '${required}' artwork`);
  }
  return chunks;
}

export function validateDistributionConfiguration(
  baseConfig: unknown,
  windowsConfig: unknown,
  macosConfig: unknown,
  entitlementsPlist: string,
): void {
  if (!isRecord(baseConfig) || !isRecord(baseConfig.bundle)) {
    throw new Error("base Tauri bundle configuration is missing");
  }
  if (baseConfig.identifier !== MACOS_RELEASE_POLICY.bundleIdentifier) {
    throw new Error("stable bundle identifier changed");
  }
  if ("targets" in baseConfig.bundle || "windows" in baseConfig.bundle || "macOS" in baseConfig.bundle) {
    throw new Error("platform bundle configuration must not leak into the neutral base");
  }
  if (baseConfig.bundle.createUpdaterArtifacts !== false) {
    throw new Error("release publishing/updater artifacts must remain disabled");
  }
  const baseIcons = stringArray(baseConfig.bundle.icon);
  if (!baseIcons || baseIcons.join(",") !== "icons/icon.png") {
    throw new Error("neutral Tauri context must retain one non-platform fallback icon");
  }

  if (!isRecord(windowsConfig) || !isRecord(windowsConfig.bundle)) {
    throw new Error("Windows Tauri bundle configuration is missing");
  }
  const windowsTargets = stringArray(windowsConfig.bundle.targets);
  if (!windowsTargets || windowsTargets.length !== 1 || windowsTargets[0] !== "nsis") {
    throw new Error("Windows must retain the NSIS-only bundle target");
  }
  if (!isRecord(windowsConfig.bundle.windows) || !isRecord(windowsConfig.bundle.windows.nsis)) {
    throw new Error("Windows NSIS configuration is missing");
  }

  if (!isRecord(macosConfig) || !isRecord(macosConfig.bundle)) {
    throw new Error("macOS Tauri bundle configuration is missing");
  }
  const macosTargets = stringArray(macosConfig.bundle.targets);
  if (!macosTargets || macosTargets.join(",") !== "app,dmg") {
    throw new Error("macOS must build app and dmg targets only");
  }
  const icons = stringArray(macosConfig.bundle.icon);
  if (!icons || icons.length !== 1 || icons[0] !== MACOS_RELEASE_POLICY.iconPath) {
    throw new Error("macOS must use the generated ICNS icon");
  }
  if (!isRecord(macosConfig.bundle.macOS)) throw new Error("macOS bundle policy is missing");
  if (macosConfig.bundle.macOS.minimumSystemVersion !== MACOS_RELEASE_POLICY.minimumSystemVersion) {
    throw new Error("macOS minimum system version changed");
  }
  if (macosConfig.bundle.macOS.entitlements !== MACOS_RELEASE_POLICY.entitlementsPath) {
    throw new Error("macOS entitlement path changed");
  }
  const description = `${String(macosConfig.bundle.shortDescription ?? "")} ${String(
    macosConfig.bundle.longDescription ?? "",
  )}`.toLowerCase();
  if (!description.includes("staged") || !description.includes("disabled")) {
    throw new Error("macOS prepared metadata must not claim released support");
  }

  if (!/<dict\s*\/>/.test(entitlementsPlist) || /<key>/.test(entitlementsPlist)) {
    throw new Error("Phase 7 entitlement policy must remain an explicit empty dictionary");
  }
  for (const forbidden of [
    "com.apple.security.app-sandbox",
    "com.apple.security.get-task-allow",
    "com.apple.security.cs.allow-jit",
    "com.apple.security.cs.allow-unsigned-executable-memory",
    "com.apple.security.cs.disable-library-validation",
    "com.apple.security.cs.disable-executable-page-protection",
    "com.apple.security.cs.allow-dyld-environment-variables",
  ]) {
    if (entitlementsPlist.includes(forbidden)) {
      throw new Error(`forbidden entitlement '${forbidden}' is configured`);
    }
  }
}

function withinRoot(root: string, path: string): boolean {
  const normalizedRoot = resolve(root);
  const normalizedPath = resolve(path);
  return normalizedPath === normalizedRoot || normalizedPath.startsWith(`${normalizedRoot}${sep}`);
}

export function nestedCodeSigningOrder(appPath: string, candidates: string[]): string[] {
  const root = resolve(appPath);
  const unique = new Set<string>();
  for (const candidate of candidates) {
    const resolved = resolve(candidate);
    if (!withinRoot(root, resolved) || resolved === root) {
      throw new Error(`nested signing candidate escapes the app bundle: ${candidate}`);
    }
    unique.add(resolved);
  }
  return [...unique].sort((left, right) => {
    const leftDepth = relative(root, left).split(sep).length;
    const rightDepth = relative(root, right).split(sep).length;
    return rightDepth - leftDepth || left.localeCompare(right);
  });
}

function command(program: string, args: string[], purpose: string, secrets: string[]): ReleaseCommand {
  return {
    program,
    args,
    redactedArgs: args.map((arg) => (secrets.includes(arg) ? "<redacted>" : arg)),
    purpose,
  };
}

export function buildReleaseCommandPlan(context: ReleaseCommandContext): ReleaseCommand[] {
  const nested = nestedCodeSigningOrder(context.appPath, context.nestedCodePaths);
  const signingKeychainArgs = context.keychainPath ? ["--keychain", context.keychainPath] : [];
  const nestedSigningArgs = (path: string) => [
    "--force",
    "--sign",
    context.identity,
    "--options",
    "runtime",
    "--timestamp",
    ...signingKeychainArgs,
    path,
  ];
  const appSigningArgs = [
    "--force",
    "--sign",
    context.identity,
    "--options",
    "runtime",
    "--timestamp",
    "--entitlements",
    context.entitlementsPath,
    ...signingKeychainArgs,
    context.appPath,
  ];
  const secrets = [context.identity, context.keychainProfile, context.keychainPath ?? ""].filter(Boolean);
  const notaryArgs = [
    "notarytool",
    "submit",
    context.dmgPath,
    "--keychain-profile",
    context.keychainProfile,
    ...(context.keychainPath ? ["--keychain", context.keychainPath] : []),
    "--wait",
    "--timeout",
    "2h",
    "--output-format",
    "json",
  ];
  return [
    ...nested.map((path) => command("codesign", nestedSigningArgs(path), "sign nested code", secrets)),
    command("codesign", appSigningArgs, "sign application bundle", secrets),
    command("codesign", ["--verify", "--deep", "--strict", "--verbose=4", context.appPath], "verify application signatures", secrets),
    command(
      "codesign",
      ["--force", "--sign", context.identity, "--timestamp", ...signingKeychainArgs, context.dmgPath],
      "sign disk image",
      secrets,
    ),
    command("xcrun", notaryArgs, "submit and poll notarization", secrets),
    command("xcrun", ["stapler", "staple", context.dmgPath], "staple notarization ticket", secrets),
    command("xcrun", ["stapler", "validate", context.dmgPath], "validate notarization ticket", secrets),
    command("spctl", ["--assess", "--type", "open", "--context", "context:primary-signature", "--verbose=4", context.dmgPath], "assess disk image with Gatekeeper", secrets),
  ];
}

export function redactSecrets(text: string, secrets: string[]): string {
  return secrets
    .filter((secret) => secret.length > 0)
    .sort((left, right) => right.length - left.length)
    .reduce((redacted, secret) => redacted.split(secret).join("<redacted>"), text);
}

function acceptedNotaryResponse(response: unknown): boolean {
  return (
    isRecord(response) &&
    response.status === "Accepted" &&
    typeof response.id === "string" &&
    response.id.trim().length > 0
  );
}

export function evaluateNotaryFixture(testCase: NotaryFixtureCase): FixtureEvaluation {
  let outcome: FixtureOutcome;
  if (testCase.responseSource === "cache") outcome = "cachedResultRefused";
  else if (testCase.timedOut) outcome = "timedOut";
  else if (!isRecord(testCase.response)) outcome = "malformedResponse";
  else if (testCase.submittedArtifactSha256 !== testCase.verifiedArtifactSha256) {
    outcome = "artifactMismatch";
  } else if (!acceptedNotaryResponse(testCase.response)) outcome = "rejected";
  else if (!testCase.stapleValidated) outcome = "missingTicket";
  else outcome = "simulatedAccepted";

  if (outcome !== testCase.expectedOutcome) {
    throw new Error(`fixture '${testCase.id}' expected ${testCase.expectedOutcome}, got ${outcome}`);
  }
  return {
    id: testCase.id,
    outcome,
    evidenceType: "simulated",
    candidateReadyForFinalValidation: false,
    releaseEligible: false,
    finalPhaseIssue: MACOS_RELEASE_POLICY.finalPhaseIssue,
  };
}

export function evaluateCredentialedCandidate(
  evidence: CredentialedCandidateEvidence,
): CredentialedEvaluation {
  const failures: string[] = [];
  if (!/^[0-9a-f]{40}$/.test(evidence.sourceCommit)) failures.push("source commit is not exact");
  if (!evidence.sourceTreeClean) failures.push("source tree is dirty");
  if (evidence.bundleIdentifier !== MACOS_RELEASE_POLICY.bundleIdentifier) failures.push("bundle identifier mismatch");
  if (evidence.minimumSystemVersion !== MACOS_RELEASE_POLICY.minimumSystemVersion) failures.push("minimum system version mismatch");
  if (evidence.architectures.join(",") !== MACOS_RELEASE_POLICY.releaseArchitecture) failures.push("release architecture mismatch");
  if (evidence.identityClass !== "developerId") failures.push("Developer ID identity missing");
  if (!evidence.expectedTeamIdentifier || evidence.observedTeamIdentifier !== evidence.expectedTeamIdentifier) failures.push("team identity mismatch");
  if (!evidence.hardenedRuntime) failures.push("hardened runtime missing");
  if (evidence.entitlements.length !== 0) failures.push("unexpected entitlements present");
  if (!evidence.nestedCodeVerified) failures.push("nested code is unverified");
  if (!evidence.designatedRequirementVerified) failures.push("designated requirement is unverified");
  if (!evidence.systemLibrariesOnly) failures.push("non-system linked library detected");
  if (evidence.privateMaterialBundled) failures.push("private material is bundled");
  if (!evidence.checksumVerified) failures.push("checksum is unverified");
  if (evidence.notaryResponseSource !== "currentProcess") failures.push("cached notarization result refused");
  if (evidence.notaryStatus !== "Accepted" || !evidence.notarySubmissionId) failures.push("notarization not accepted");
  if (evidence.submittedArtifactSha256 !== evidence.verifiedArtifactSha256) failures.push("artifact digest mismatch");
  if (!/^[0-9a-f]{64}$/.test(evidence.stapledArtifactSha256)) failures.push("stapled artifact digest is invalid");
  if (
    evidence.stapledArtifactSha256 !== evidence.copiedArtifactSha256 ||
    evidence.copiedArtifactSha256 !== evidence.checksumArtifactSha256
  ) {
    failures.push("final artifact digest mismatch");
  }
  if (!evidence.stapleValidated) failures.push("notarization ticket missing");
  if (!evidence.gatekeeperAccepted) failures.push("Gatekeeper assessment failed");
  if (evidence.secretsLeaked) failures.push("secret leakage detected");
  return {
    candidateReadyForFinalValidation: failures.length === 0,
    releaseEligible: false,
    finalPhaseIssue: MACOS_RELEASE_POLICY.finalPhaseIssue,
    failures,
  };
}

export function validateCredentialInputs(identity: string, keychainProfile: string, teamId: string): void {
  if (!/^Developer ID Application: .+ \([A-Z0-9]{10}\)$/.test(identity)) {
    throw new Error("AMC_MACOS_SIGNING_IDENTITY must name one Developer ID Application identity");
  }
  if (!/^[A-Z0-9]{10}$/.test(teamId) || !identity.endsWith(`(${teamId})`)) {
    throw new Error("AMC_MACOS_TEAM_ID must match the Developer ID identity");
  }
  if (!/^[A-Za-z0-9._-]{1,128}$/.test(keychainProfile)) {
    throw new Error("AMC_MACOS_NOTARY_PROFILE must be a keychain profile name, not raw credentials");
  }
}

export function artifactBasename(path: string): string {
  const name = basename(path);
  if (!name || name === "." || name === "..") throw new Error("artifact path has no safe basename");
  return name;
}

export function createSha256Manifest(entries: Array<{ name: string; sha256: string }>): string {
  if (entries.length === 0) throw new Error("checksum manifest must contain at least one artifact");
  const names = new Set<string>();
  const lines = entries.map((entry) => {
    if (artifactBasename(entry.name) !== entry.name || /[\r\n]/.test(entry.name)) {
      throw new Error("checksum artifact name must be one safe basename");
    }
    if (!/^[0-9a-f]{64}$/.test(entry.sha256)) throw new Error("checksum must be lowercase SHA-256");
    if (names.has(entry.name)) throw new Error(`duplicate checksum artifact '${entry.name}'`);
    names.add(entry.name);
    return `${entry.sha256}  ${entry.name}`;
  });
  return `${lines.sort().join("\n")}\n`;
}

export function verifySha256Manifest(
  manifest: string,
  entries: Array<{ name: string; sha256: string }>,
): void {
  if (manifest !== createSha256Manifest(entries)) throw new Error("checksum manifest mismatch");
}

export function validateSystemLibraries(libraries: string[], allowedPrefixes: string[]): void {
  if (libraries.length === 0) throw new Error("Mach-O dependency inventory is empty");
  if (allowedPrefixes.length === 0) throw new Error("system library allowlist is empty");
  const unexpected = libraries.filter((library) =>
    !allowedPrefixes.some((prefix) => library.startsWith(prefix)),
  );
  if (unexpected.length > 0) {
    throw new Error(`non-system Mach-O dependencies found: ${unexpected.join(", ")}`);
  }
}

export function validateDesignatedRequirement(
  requirement: string,
  bundleIdentifier: string,
  teamIdentifier: string,
): void {
  if (
    !requirement.includes(`identifier \"${bundleIdentifier}\"`) ||
    !requirement.includes("anchor apple generic") ||
    !requirement.includes("subject.OU]") ||
    !requirement.includes(teamIdentifier)
  ) {
    throw new Error("Developer ID designated requirement does not bind the expected app and team");
  }
}

export function parseDesignatedRequirement(output: string): string {
  const requirement = output.match(/(?:^|\n)(designated => [^\r\n]+)/)?.[1]?.trim();
  if (!requirement) {
    throw new Error("codesign output does not contain a designated requirement");
  }
  return requirement;
}
