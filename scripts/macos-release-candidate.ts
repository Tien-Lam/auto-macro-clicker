import { existsSync, mkdtempSync, mkdirSync, readFileSync, readdirSync, lstatSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, dirname, extname, join, resolve, sep } from "node:path";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import {
  MACOS_RELEASE_POLICY,
  artifactBasename,
  buildReleaseCommandPlan,
  createSha256Manifest,
  evaluateCredentialedCandidate,
  nestedCodeSigningOrder,
  parseDesignatedRequirement,
  redactSecrets,
  sha256,
  validateCredentialInputs,
  validateDesignatedRequirement,
  validateSystemLibraries,
  verifySha256Manifest,
  type CredentialedCandidateEvidence,
} from "./lib/macos-release-contract";
import { validateMacosBuildIdentity } from "./lib/macos-build-identity";

type CommandResult = { stdout: string; stderr: string };

function fail(message: string): never {
  throw new Error(message);
}

function argument(name: string): string {
  const index = process.argv.indexOf(name);
  if (index < 0 || !process.argv[index + 1]) fail(`missing required ${name} argument`);
  return process.argv[index + 1];
}

function requiredEnvironment(name: string): string {
  const value = process.env[name]?.trim();
  if (!value) fail(`missing required ${name} environment variable`);
  return value;
}

function run(
  program: string,
  args: string[],
  purpose: string,
  secrets: string[],
  options: { cwd?: string; timeoutMs?: number } = {},
): CommandResult {
  process.stdout.write(`${purpose}...\n`);
  const result = spawnSync(program, args, {
    cwd: options.cwd,
    encoding: "utf8",
    timeout: options.timeoutMs,
    env: { ...process.env, LC_ALL: "C", LANG: "C" },
  });
  const stdout = redactSecrets(result.stdout ?? "", secrets);
  const stderr = redactSecrets(result.stderr ?? "", secrets);
  if (result.error) fail(`${purpose} could not start: ${redactSecrets(result.error.message, secrets)}`);
  if (result.status !== 0) {
    fail(`${purpose} failed with exit ${String(result.status)}\n${stdout}\n${stderr}`.trim());
  }
  return { stdout, stderr };
}

function fileSha256(path: string): string {
  return sha256(readFileSync(path));
}

function linkedLibraries(executablePath: string, secrets: string[]): string[] {
  return run("otool", ["-L", executablePath], "inspect linked libraries", secrets).stdout
    .split("\n")
    .slice(1)
    .map((line) => line.trim().split(" (")[0])
    .filter(Boolean)
    .sort();
}

function collectForbiddenMaterial(root: string): string[] {
  const forbidden: string[] = [];
  const visit = (path: string): void => {
    for (const entry of readdirSync(path, { withFileTypes: true })) {
      const child = join(path, entry.name);
      if (entry.isDirectory()) visit(child);
      else if (
        /\.(?:p12|pfx|cer|crt|pem|key|p8|mobileprovision|provisionprofile)$/i.test(entry.name) ||
        /^AuthKey_.+\.p8$/i.test(entry.name)
      ) {
        forbidden.push(child.slice(root.length + 1));
      }
    }
  };
  visit(root);
  return forbidden.sort();
}

export function refuseLocalDevelopmentApp(path: string): void {
  if (existsSync(join(path, "Contents", "Resources", "amc-local-development.json"))) {
    fail("local-development app cannot be promoted as a credentialed candidate");
  }
}

function validateUnsignedSource(path: string, secrets: string[]): void {
  refuseLocalDevelopmentApp(path);
  const result = spawnSync("codesign", ["--display", "--verbose=4", path], {
    encoding: "utf8",
    env: { ...process.env, LC_ALL: "C", LANG: "C" },
  });
  if (result.error) fail(`source signature inspection could not start: ${redactSecrets(result.error.message, secrets)}`);
  const output = redactSecrets(`${result.stdout ?? ""}\n${result.stderr ?? ""}`, secrets);
  if (/(?:^|\n)Authority=/.test(output) || /(?:^|\n)TeamIdentifier=(?!not set)/.test(output)) {
    fail("source app must be unsigned or ad-hoc before controlled Developer ID signing");
  }
  if (result.status !== 0 && !output.includes("code object is not signed at all")) {
    fail("unable to establish the unsigned/ad-hoc source identity");
  }
}

function plistValue(plistPath: string, key: string, secrets: string[]): string {
  return run("plutil", ["-extract", key, "raw", "-o", "-", plistPath], `read ${key}`, secrets).stdout.trim();
}

function isMachO(path: string): boolean {
  const bytes = readFileSync(path).subarray(0, 4);
  if (bytes.length !== 4) return false;
  const magic = bytes.toString("hex");
  return ["cafebabe", "bebafeca", "cafebabf", "bfbafeca", "feedface", "cefaedfe", "feedfacf", "cffaedfe"].includes(magic);
}

export function discoverNestedCode(appPath: string): string[] {
  const appRoot = resolve(appPath);
  const roots = ["Frameworks", "PlugIns", "XPCServices", "Helpers", "Library/LoginItems"]
    .map((entry) => join(appPath, "Contents", entry));
  const candidates = new Set<string>();
  const bundleExtensions = new Set([".app", ".framework", ".xpc", ".appex", ".plugin", ".bundle"]);

  const visit = (path: string): void => {
    const stat = lstatSync(path);
    if (stat.isSymbolicLink()) {
      const target = realpathSync(path);
      if (target !== appRoot && !target.startsWith(`${appRoot}${sep}`)) {
        fail(`nested code symbolic link escapes the app bundle: ${basename(path)}`);
      }
      return;
    }
    if (stat.isDirectory()) {
      if (bundleExtensions.has(extname(path))) candidates.add(path);
      for (const entry of readdirSync(path)) visit(join(path, entry));
      return;
    }
    if (stat.isFile() && isMachO(path)) candidates.add(path);
  };

  for (const root of roots) {
    try {
      visit(root);
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code !== "ENOENT") throw error;
    }
  }
  return nestedCodeSigningOrder(appPath, [...candidates]);
}

export function discoverMachOFiles(appPath: string): string[] {
  const appRoot = resolve(appPath);
  const files: string[] = [];
  const visit = (path: string): void => {
    const stat = lstatSync(path);
    if (stat.isSymbolicLink()) {
      const target = realpathSync(path);
      if (target !== appRoot && !target.startsWith(`${appRoot}${sep}`)) {
        fail(`Mach-O inventory symbolic link escapes the app bundle: ${basename(path)}`);
      }
      return;
    }
    if (stat.isDirectory()) {
      for (const entry of readdirSync(path)) visit(join(path, entry));
    } else if (stat.isFile() && isMachO(path)) {
      files.push(path);
    }
  };
  visit(appRoot);
  return files.sort();
}

function parseCodesignDetails(output: string): {
  identifier: string;
  teamIdentifier: string;
  cdHash: string;
  hardenedRuntime: boolean;
} {
  const identifier = output.match(/(?:^|\n)Identifier=([^\n]+)/)?.[1]?.trim() ?? "";
  const team = output.match(/(?:^|\n)TeamIdentifier=([^\n]+)/)?.[1]?.trim() ?? "";
  const cdHash = output.match(/(?:^|\n)CDHash=([^\n]+)/)?.[1]?.trim() ?? "";
  const hardenedRuntime = /flags=0x[0-9a-f]+\([^)]*\bruntime\b[^)]*\)/i.test(output);
  return { identifier, teamIdentifier: team, cdHash, hardenedRuntime };
}

function fileHashInventory(repositoryRoot: string, paths: string[]): Record<string, string> {
  return Object.fromEntries(paths.map((path) => [path, fileSha256(join(repositoryRoot, path))]));
}

function entitlementKeys(output: string): string[] {
  return [...output.matchAll(/<key>([^<]+)<\/key>/g)].map((match) => match[1]).sort();
}

function parseArchitectures(output: string): string[] {
  return output.trim().split(/\s+/).filter(Boolean).sort();
}

function safeNotaryResponse(raw: string): { id: string; status: string } {
  let parsed: unknown;
  try {
    parsed = JSON.parse(raw);
  } catch {
    fail("notarytool returned malformed JSON");
  }
  if (
    typeof parsed !== "object" ||
    parsed === null ||
    Array.isArray(parsed) ||
    typeof (parsed as Record<string, unknown>).id !== "string" ||
    typeof (parsed as Record<string, unknown>).status !== "string"
  ) {
    fail("notarytool response is missing id or status");
  }
  return {
    id: (parsed as Record<string, string>).id,
    status: (parsed as Record<string, string>).status,
  };
}

export function runCredentialedMacosCandidate(): void {
  if (process.platform !== "darwin") fail("credentialed macOS candidate production requires Darwin");
  if (process.env.AMC_MACOS_RELEASE_AUTHORIZED !== MACOS_RELEASE_POLICY.finalPhaseIssue) {
    fail(`set AMC_MACOS_RELEASE_AUTHORIZED=${MACOS_RELEASE_POLICY.finalPhaseIssue} only for the Final Phase candidate run`);
  }

  const sourceApp = resolve(argument("--app"));
  const outputDirectory = resolve(argument("--output-dir"));
  const repositoryRoot = resolve(dirname(fileURLToPath(import.meta.url)), "..");
  const expectedSourceApp = join(
    repositoryRoot,
    "src-tauri/target/aarch64-apple-darwin/release/bundle/macos/Auto Macro Clicker.app",
  );
  if (sourceApp !== expectedSourceApp) fail("candidate source app must be the standard Apple Silicon build output");
  if (outputDirectory === repositoryRoot || outputDirectory.startsWith(`${repositoryRoot}${sep}`)) {
    fail("candidate output directory must be outside the source tree");
  }
  const entitlementsPath = join(repositoryRoot, "src-tauri", MACOS_RELEASE_POLICY.entitlementsPath);
  const securityPolicy = JSON.parse(
    readFileSync(join(repositoryRoot, "tests/fixtures/macos-security-policy.json"), "utf8"),
  ) as { allowedSystemLibraryPrefixes: string[] };
  const identity = requiredEnvironment("AMC_MACOS_SIGNING_IDENTITY");
  const teamId = requiredEnvironment("AMC_MACOS_TEAM_ID");
  const keychainProfile = requiredEnvironment("AMC_MACOS_NOTARY_PROFILE");
  const buildCommit = requiredEnvironment("AMC_MACOS_BUILD_COMMIT");
  const buildWorkflowRef = requiredEnvironment("AMC_MACOS_BUILD_WORKFLOW_REF");
  const buildRunId = requiredEnvironment("AMC_MACOS_BUILD_RUN_ID");
  const buildRunAttempt = requiredEnvironment("AMC_MACOS_BUILD_RUN_ATTEMPT");
  const buildRepository = requiredEnvironment("AMC_MACOS_BUILD_REPOSITORY");
  const capabilityGate = requiredEnvironment("AMC_MACOS_CAPABILITY_GATE");
  if (capabilityGate !== MACOS_RELEASE_POLICY.capabilityGate) {
    fail(`credentialed candidate must use the ${MACOS_RELEASE_POLICY.capabilityGate} capability gate`);
  }
  const keychainPath = process.env.AMC_MACOS_NOTARY_KEYCHAIN?.trim();
  validateCredentialInputs(identity, keychainProfile, teamId);
  const secrets = [identity, keychainProfile, keychainPath ?? ""].filter(Boolean);

  const sourceCommit = run("git", ["rev-parse", "HEAD"], "resolve source commit", secrets, { cwd: repositoryRoot }).stdout.trim();
  if (!/^[0-9a-f]{40}$/.test(sourceCommit)) fail("source commit is unavailable");
  if (buildCommit !== sourceCommit) fail("candidate build commit does not match the checked-out source");
  const initialStatus = run("git", ["status", "--porcelain", "--untracked-files=all"], "verify clean source", secrets, { cwd: repositoryRoot }).stdout.trim();
  if (initialStatus) fail("credentialed candidate production requires a clean source tree");
  validateUnsignedSource(sourceApp, secrets);

  const sourceInfo = join(sourceApp, "Contents", "Info.plist");
  const sourceExecutable = plistValue(sourceInfo, "CFBundleExecutable", secrets);
  if (artifactBasename(sourceExecutable) !== sourceExecutable) fail("source bundle executable name is unsafe");
  validateMacosBuildIdentity(run(
    join(sourceApp, "Contents", "MacOS", sourceExecutable),
    ["--amc-build-identity"],
    "inspect embedded build identity",
    secrets,
  ).stdout, capabilityGate, sourceCommit);

  mkdirSync(outputDirectory, { recursive: true });
  const workDirectory = mkdtempSync(join(tmpdir(), "auto-macro-clicker-candidate-"));
  const stagedApp = join(workDirectory, artifactBasename(sourceApp));
  const createdOutputs: string[] = [];
  let candidateComplete = false;
  try {
    run("ditto", [sourceApp, stagedApp], "stage unsigned application", secrets);

  const infoPlist = join(stagedApp, "Contents", "Info.plist");
  const bundleIdentifier = plistValue(infoPlist, "CFBundleIdentifier", secrets);
  const minimumSystemVersion = plistValue(infoPlist, "LSMinimumSystemVersion", secrets);
  const version = plistValue(infoPlist, "CFBundleShortVersionString", secrets);
  if (bundleIdentifier !== MACOS_RELEASE_POLICY.bundleIdentifier) fail("staged bundle identifier mismatch");
  if (minimumSystemVersion !== MACOS_RELEASE_POLICY.minimumSystemVersion) fail("staged minimum system version mismatch");
  const executable = plistValue(infoPlist, "CFBundleExecutable", secrets);
  if (artifactBasename(executable) !== executable) fail("staged bundle executable name is unsafe");
  const executablePath = join(stagedApp, "Contents", "MacOS", executable);
  const architectures = parseArchitectures(run("lipo", ["-archs", executablePath], "inspect release architectures", secrets).stdout);
  if (architectures.join(",") !== MACOS_RELEASE_POLICY.releaseArchitecture) {
    fail(`candidate must be Apple Silicon-only; observed ${architectures.join(",")}`);
  }
  const machOFiles = discoverMachOFiles(stagedApp);
  if (!machOFiles.includes(executablePath)) fail("main executable is absent from the Mach-O inventory");
  const systemLibraries = [...new Set(machOFiles.flatMap((path) => linkedLibraries(path, secrets)))].sort();
  validateSystemLibraries(systemLibraries, securityPolicy.allowedSystemLibraryPrefixes);
  if (collectForbiddenMaterial(stagedApp).length > 0) fail("application bundle contains private credential material");

  const nestedCodePaths = discoverNestedCode(stagedApp);
  const dmgName = `Auto Macro Clicker_${version}_aarch64.dmg`;
  const appArchiveName = `Auto Macro Clicker_${version}_aarch64.app.zip`;
  const stagedDmg = join(workDirectory, dmgName);
  const finalApp = join(outputDirectory, basename(stagedApp));
  const finalAppArchive = join(outputDirectory, appArchiveName);
  const finalDmg = join(outputDirectory, dmgName);
  const manifestPath = join(outputDirectory, "promotion-manifest.json");
  const checksumPath = join(outputDirectory, "SHA256SUMS");
  for (const path of [finalApp, finalAppArchive, finalDmg, manifestPath, checksumPath]) {
    if (existsSync(path)) fail(`candidate output already exists: ${basename(path)}`);
  }
  const plan = buildReleaseCommandPlan({
    appPath: stagedApp,
    dmgPath: stagedDmg,
    entitlementsPath,
    identity,
    keychainProfile,
    ...(keychainPath ? { keychainPath } : {}),
    nestedCodePaths,
  });

  for (const entry of plan.filter((item) => item.purpose === "sign nested code" || item.purpose === "sign application bundle")) {
    run(entry.program, entry.args, entry.purpose, secrets);
  }
  for (const path of [...nestedCodePaths, stagedApp]) {
    run("codesign", ["--verify", "--strict", "--verbose=4", path], "verify signed code", secrets);
  }
  const nestedCodeIdentities = [];
  for (const path of nestedCodePaths) {
    const nestedDetailsOutput = run("codesign", ["--display", "--verbose=4", path], "inspect nested signature", secrets);
    const nestedDetails = parseCodesignDetails(`${nestedDetailsOutput.stdout}\n${nestedDetailsOutput.stderr}`);
    if (nestedDetails.teamIdentifier !== teamId || !nestedDetails.hardenedRuntime) {
      fail("nested code does not carry the expected Developer ID team and hardened runtime");
    }
    const nestedEntitlementsOutput = run(
      "codesign",
      ["--display", "--entitlements", ":-", path],
      "inspect nested entitlements",
      secrets,
    );
    if (entitlementKeys(`${nestedEntitlementsOutput.stdout}\n${nestedEntitlementsOutput.stderr}`).length > 0) {
      fail("nested code contains unexpected entitlements");
    }
    const nestedRequirementOutput = run(
      "codesign",
      ["--display", "--requirements", "-", path],
      "inspect nested designated requirement",
      secrets,
    );
    const nestedRequirement = parseDesignatedRequirement(
      `${nestedRequirementOutput.stdout}\n${nestedRequirementOutput.stderr}`,
    );
    if (!nestedDetails.identifier || !nestedDetails.cdHash || !nestedRequirement) {
      fail("nested code identity is incomplete");
    }
    nestedCodeIdentities.push({
      path: path.slice(stagedApp.length + 1),
      identifier: nestedDetails.identifier,
      teamIdentifier: nestedDetails.teamIdentifier,
      cdHash: nestedDetails.cdHash,
      hardenedRuntime: nestedDetails.hardenedRuntime,
      entitlements: [],
      designatedRequirementSha256: sha256(nestedRequirement),
    });
  }
  run("codesign", ["--verify", "--deep", "--strict", "--verbose=4", stagedApp], "verify complete application signature", secrets);
  const detailsOutput = run("codesign", ["--display", "--verbose=4", stagedApp], "inspect application signature", secrets);
  const details = parseCodesignDetails(`${detailsOutput.stdout}\n${detailsOutput.stderr}`);
  if (!details.identifier || !details.cdHash) fail("application signing identity is incomplete");
  const entitlementOutput = run("codesign", ["--display", "--entitlements", ":-", stagedApp], "inspect application entitlements", secrets);
  const entitlements = entitlementKeys(`${entitlementOutput.stdout}\n${entitlementOutput.stderr}`);
  const requirementOutput = run("codesign", ["--display", "--requirements", "-", stagedApp], "inspect designated requirement", secrets);
  const designatedRequirement = parseDesignatedRequirement(
    `${requirementOutput.stdout}\n${requirementOutput.stderr}`,
  );
  validateDesignatedRequirement(designatedRequirement, bundleIdentifier, teamId);

  const dmgContents = join(workDirectory, "dmg");
  mkdirSync(dmgContents);
  run("ditto", [stagedApp, join(dmgContents, basename(stagedApp))], "stage signed application for disk image", secrets);
  run("ln", ["-s", "/Applications", join(dmgContents, "Applications")], "add Applications link", secrets);
  run("hdiutil", ["create", "-fs", "HFS+", "-format", "UDZO", "-volname", "Auto Macro Clicker", "-srcfolder", dmgContents, stagedDmg], "create distribution disk image", secrets);
  run("hdiutil", ["verify", stagedDmg], "verify disk image structure", secrets);

  const signDmg = plan.find((entry) => entry.purpose === "sign disk image");
  if (!signDmg) fail("release command plan omitted disk image signing");
  run(signDmg.program, signDmg.args, signDmg.purpose, secrets);
  run("codesign", ["--verify", "--strict", "--verbose=4", stagedDmg], "verify disk image signature", secrets);
  const submittedArtifactSha256 = fileSha256(stagedDmg);

  const submit = plan.find((entry) => entry.purpose === "submit and poll notarization");
  if (!submit) fail("release command plan omitted notarization");
  const notaryResult = run(submit.program, submit.args, submit.purpose, secrets, { timeoutMs: 2 * 60 * 60 * 1000 + 60_000 });
  const notary = safeNotaryResponse(notaryResult.stdout);
  if (notary.status !== "Accepted") fail(`notarization ended with status '${notary.status}'`);
  const verifiedArtifactSha256 = fileSha256(stagedDmg);
  if (submittedArtifactSha256 !== verifiedArtifactSha256) fail("disk image changed during notarization submission");

  const staple = plan.find((entry) => entry.purpose === "staple notarization ticket");
  const validateStaple = plan.find((entry) => entry.purpose === "validate notarization ticket");
  const assess = plan.find((entry) => entry.purpose === "assess disk image with Gatekeeper");
  if (!staple || !validateStaple || !assess) fail("release command plan omitted final verification");
  run(staple.program, staple.args, staple.purpose, secrets);
  run(validateStaple.program, validateStaple.args, validateStaple.purpose, secrets);
  run(assess.program, assess.args, assess.purpose, secrets);

  const stapledArtifactSha256 = fileSha256(stagedDmg);
  const finalExecutableSha256 = fileSha256(join(stagedApp, "Contents", "MacOS", executable));
  const finalStatus = run("git", ["status", "--porcelain", "--untracked-files=all"], "reverify clean source", secrets, { cwd: repositoryRoot }).stdout.trim();

  createdOutputs.push(finalApp);
  run("ditto", [stagedApp, finalApp], "preserve signed application candidate", secrets);
  createdOutputs.push(finalAppArchive);
  run(
    "ditto",
    ["-c", "-k", "--sequesterRsrc", "--keepParent", finalApp, finalAppArchive],
    "archive exact signed application candidate",
    secrets,
  );
  rmSync(finalApp, { recursive: true });
  createdOutputs.push(finalDmg);
  run("ditto", [stagedDmg, finalDmg], "preserve notarized disk image candidate", secrets);
  const copiedArtifactSha256 = fileSha256(finalDmg);
  const checksumArtifactSha256 = copiedArtifactSha256;
  const appArchiveSha256 = fileSha256(finalAppArchive);
  const checksumManifest = createSha256Manifest([
    { name: basename(finalDmg), sha256: checksumArtifactSha256 },
    { name: basename(finalAppArchive), sha256: appArchiveSha256 },
  ]);
  verifySha256Manifest(checksumManifest, [
    { name: basename(finalDmg), sha256: fileSha256(finalDmg) },
    { name: basename(finalAppArchive), sha256: fileSha256(finalAppArchive) },
  ]);
  createdOutputs.push(checksumPath);
  writeFileSync(checksumPath, checksumManifest, { mode: 0o600 });
  const evidence: CredentialedCandidateEvidence = {
    schemaVersion: 1,
    evidenceType: "credentialedLive",
    sourceCommit,
    sourceTreeClean: finalStatus.length === 0,
    bundleIdentifier,
    minimumSystemVersion,
    architectures,
    identityClass: "developerId",
    expectedTeamIdentifier: teamId,
    observedTeamIdentifier: details.teamIdentifier,
    hardenedRuntime: details.hardenedRuntime,
    entitlements,
    nestedCodeVerified: true,
    designatedRequirementVerified: true,
    systemLibrariesOnly: true,
    privateMaterialBundled: false,
    checksumVerified: true,
    notaryResponseSource: "currentProcess",
    notaryStatus: notary.status,
    notarySubmissionId: notary.id,
    submittedArtifactSha256,
    verifiedArtifactSha256,
    stapledArtifactSha256,
    copiedArtifactSha256,
    checksumArtifactSha256,
    stapleValidated: true,
    gatekeeperAccepted: true,
    secretsLeaked: false,
  };
  const evaluation = evaluateCredentialedCandidate(evidence);
  if (!evaluation.candidateReadyForFinalValidation) {
    fail(`candidate evidence failed closed: ${evaluation.failures.join("; ")}`);
  }

  const dependencyLockfiles = fileHashInventory(repositoryRoot, [
    "bun.lock",
    "src-tauri/Cargo.lock",
  ]);
  const releaseConfiguration = fileHashInventory(repositoryRoot, [
    "mise.toml",
    "package.json",
    "src-tauri/Cargo.toml",
    "src-tauri/tauri.conf.json",
    "src-tauri/tauri.macos.conf.json",
    "src-tauri/macos/Entitlements.plist",
    ".github/workflows/macos-final-candidate.yml",
    "scripts/macos-release-candidate.ts",
    "scripts/lib/macos-release-contract.ts",
    "tests/fixtures/macos-security-policy.json",
  ]);
  const promotionManifest = {
    manifestSchemaVersion: 1,
    ...evidence,
    ...evaluation,
    build: {
      repository: buildRepository,
      workflowRef: buildWorkflowRef,
      runId: buildRunId,
      runAttempt: buildRunAttempt,
      sourceCommit,
      dependencyLockfiles,
      releaseConfiguration,
      capabilityGate: {
        name: capabilityGate,
        nativeRecording: true,
        selectedWindowPlayback: true,
        globalPlayback: false,
        storageActivation: false,
      },
    },
    app: {
      name: basename(finalApp),
      archiveName: basename(finalAppArchive),
      archiveSha256: appArchiveSha256,
      executableSha256: finalExecutableSha256,
      bundleIdentifier,
      version,
      minimumSystemVersion,
      architectures,
      identity: {
        identifier: details.identifier,
        teamIdentifier: details.teamIdentifier,
        cdHash: details.cdHash,
        hardenedRuntime: details.hardenedRuntime,
        designatedRequirementSha256: sha256(designatedRequirement),
      },
      entitlements: {
        sourcePath: `src-tauri/${MACOS_RELEASE_POLICY.entitlementsPath}`,
        sourceSha256: fileSha256(entitlementsPath),
        observedKeys: entitlements,
      },
      nestedCodeIdentities,
    },
    dmg: { name: basename(finalDmg), sha256: copiedArtifactSha256 },
    checksumManifest: { name: basename(checksumPath), sha256: sha256(checksumManifest) },
    linkedSystemLibraries: systemLibraries,
    machOFilesInspected: machOFiles.map((path) => path.slice(stagedApp.length + 1)),
    promotionPolicy: {
      rebuildPermittedAfterApproval: false,
      exactArtifactChecksumsRequired: true,
      publicationEnabled: false,
    },
    publication: { enabled: false, reason: "Final human release approval remains unpassed." },
  };
  const serialized = `${JSON.stringify(promotionManifest, null, 2)}\n`;
  const leaked = secrets.some((secret) => secret && serialized.includes(secret));
  if (leaked) fail("promotion manifest would leak a credential reference");
  createdOutputs.push(manifestPath);
  writeFileSync(manifestPath, serialized, { mode: 0o600 });
  candidateComplete = true;
  process.stdout.write("Credentialed candidate is ready for Final Phase validation; publishing remains disabled.\n");
  } finally {
    if (!candidateComplete) {
      for (const path of createdOutputs) rmSync(path, { recursive: true, force: true });
    }
    rmSync(workDirectory, { recursive: true, force: true });
  }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    runCredentialedMacosCandidate();
  } catch (error) {
    process.stderr.write(`macOS candidate pipeline refused: ${(error as Error).message}\n`);
    process.exitCode = 1;
  }
}
