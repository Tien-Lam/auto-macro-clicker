import { createHash } from "node:crypto";
import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, realpathSync, renameSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { discoverNestedCode } from "./macos-release-candidate";
import { validateMacosBuildIdentity, type MacosBuildIdentity } from "./lib/macos-build-identity";

const repository = resolve(fileURLToPath(new URL("..", import.meta.url)));
const app = join(repository, "src-tauri/target/aarch64-apple-darwin/release/bundle/macos/Auto Macro Clicker.app");
const marker = join(app, "Contents/Resources/amc-local-development.json");
const receipt = join(repository, "test-results/macos-local-development/build.json");
const allowedArguments = new Set(["--allow-dirty", "--verify"]);
const configurationFiles = [
  "mise.toml",
  "bun.lock",
  "src-tauri/Cargo.lock",
  "src-tauri/tauri.conf.json",
  "src-tauri/tauri.macos.conf.json",
  "src-tauri/macos/Entitlements.plist",
] as const;

function fail(message: string): never {
  throw new Error(message);
}

function command(program: string, args: string[], environment: NodeJS.ProcessEnv = {}): string {
  const result = spawnSync(program, args, {
    cwd: repository,
    env: { ...process.env, ...environment, LC_ALL: "C", LANG: "C" },
    encoding: "utf8",
    stdio: ["ignore", "pipe", "pipe"],
    maxBuffer: 16 * 1024 * 1024,
  });
  const output = `${result.stdout ?? ""}${result.stderr ?? ""}`;
  if (result.error) fail(`${program} could not start: ${result.error.message}`);
  if (result.status !== 0) fail(`${program} failed (${String(result.status)}): ${output.trim()}`);
  return output.trim();
}

function inspectUnsignedOrAdHoc(path: string): void {
  const result = spawnSync("codesign", ["--display", "--verbose=4", path], {
    cwd: repository,
    encoding: "utf8",
  });
  if (result.error) fail(`codesign inspection could not start: ${result.error.message}`);
  const output = `${result.stdout ?? ""}\n${result.stderr ?? ""}`;
  if (/^Authority=/m.test(output) || /^TeamIdentifier=(?!not set)/m.test(output)) {
    fail("refusing to modify an app with a certificate-backed signature");
  }
  if (result.status !== 0 && !output.includes("code object is not signed at all")) {
    fail(`unable to establish unsigned/ad-hoc app identity: ${output.trim()}`);
  }
}

function sha256(path: string): string {
  return createHash("sha256").update(readFileSync(path)).digest("hex");
}

function configurationSha256(): Record<string, string> {
  return Object.fromEntries(configurationFiles.map((path) => [path, sha256(join(repository, path))]));
}

function hostIdentity(): Record<string, string> {
  return {
    macosVersion: command("sw_vers", ["-productVersion"]),
    macosBuild: command("sw_vers", ["-buildVersion"]),
    architecture: command("uname", ["-m"]),
    hardwareModel: command("sysctl", ["-n", "hw.model"]),
  };
}

function adHocSignature(path: string): { cdHash: string } {
  const signature = command("codesign", ["--display", "--verbose=4", path]);
  if (/^Authority=/m.test(signature) || !/^Signature=adhoc$/m.test(signature) ||
      !/^TeamIdentifier=not set$/m.test(signature)) fail("local app contains code that is not exclusively ad-hoc signed");
  const cdHash = signature.match(/^CDHash=([0-9a-f]+)$/m)?.[1];
  if (!cdHash) fail("local app signature has no CDHash");
  return { cdHash };
}

export function requireExactLocalBuildMatch(actual: unknown, expected: unknown, field: string): void {
  if (JSON.stringify(actual) !== JSON.stringify(expected)) fail(`local build ${field} does not match current source or app`);
}

export function probeReceiptBoundLocalBuild(
  evidence: Record<string, unknown>,
  expected: { sourceCommit: string; executableSha256: string; markerSha256: string; cdHash: string },
  probe: () => string,
): MacosBuildIdentity {
  for (const field of ["sourceCommit", "executableSha256", "markerSha256", "cdHash"] as const) {
    requireExactLocalBuildMatch(evidence[field], expected[field], field);
  }
  return validateMacosBuildIdentity(probe(), "macos-local-development", expected.sourceCommit);
}

export function archivePreviousBuildReceipt(path: string, timestamp = Date.now()): string | null {
  if (!existsSync(path)) return null;
  const previous = `${path}.previous-${timestamp}-${process.pid}`;
  renameSync(path, previous);
  return previous;
}

export function verifyLocalMacosDevelopmentApp(): void {
  if (command("uname", ["-s"]) !== "Darwin" || command("uname", ["-m"]) !== "arm64") {
    fail("local build verification requires an Apple Silicon Mac");
  }
  if (command("git", ["status", "--porcelain", "--untracked-files=normal"]) !== "") {
    fail("local build evidence requires a clean working tree");
  }
  if (!existsSync(receipt)) fail("current local build receipt is missing");
  if (!existsSync(marker) || realpathSync(app) !== app) fail("local development app or marker is missing");
  const evidence = JSON.parse(readFileSync(receipt, "utf8")) as Record<string, unknown>;
  const sealedMarker = JSON.parse(readFileSync(marker, "utf8")) as Record<string, unknown>;
  const sourceCommit = command("git", ["rev-parse", "HEAD"]);
  const expectedMarker = {
    buildClass: "local-development",
    capabilityGate: "macos-local-development",
    sourceCommit,
    sourceDirty: false,
    distributable: false,
  };
  requireExactLocalBuildMatch(sealedMarker, expectedMarker, "sealed marker");
  const info = join(app, "Contents/Info.plist");
  const bundleIdentifier = command("plutil", ["-extract", "CFBundleIdentifier", "raw", "-o", "-", info]);
  const minimumMacos = command("plutil", ["-extract", "LSMinimumSystemVersion", "raw", "-o", "-", info]);
  const executableName = command("plutil", ["-extract", "CFBundleExecutable", "raw", "-o", "-", info]);
  if (!executableName || executableName.includes("/") || executableName.includes("..")) fail("invalid bundle executable");
  const executable = join(app, "Contents/MacOS", executableName);
  if (realpathSync(executable) !== executable || realpathSync(marker) !== marker) {
    fail("local app executable or marker resolves outside its expected path");
  }
  const architecture = command("lipo", ["-archs", executable]);
  command("codesign", ["--verify", "--deep", "--strict", "--verbose=2", app]);
  const { cdHash } = adHocSignature(app);
  for (const nested of discoverNestedCode(app)) adHocSignature(nested);
  // Only execute the read-only identity probe after the sealed app matches its receipt.
  const buildIdentity = probeReceiptBoundLocalBuild(
    evidence,
    { sourceCommit, executableSha256: sha256(executable), markerSha256: sha256(marker), cdHash },
    () => command(executable, ["--amc-build-identity"]),
  );
  requireExactLocalBuildMatch(evidence, {
    kind: "macosLocalDevelopmentBuild",
    evidenceType: "development-build",
    sourceCommit,
    sourceDirty: false,
    buildClass: "local-development",
    capabilityGate: "macos-local-development",
    nativeCapabilities: buildIdentity.capabilityGate,
    bundleIdentifier,
    architecture,
    minimumMacos,
    host: hostIdentity(),
    configurationSha256: configurationSha256(),
    builderSha256: sha256(fileURLToPath(import.meta.url)),
    executableSha256: sha256(executable),
    markerSha256: sha256(marker),
    signature: "ad-hoc",
    teamIdentifier: null,
    cdHash,
    developerIdSigned: false,
    notarized: false,
    gatekeeperAccepted: false,
    releaseEligible: false,
  }, "receipt");
  if (bundleIdentifier !== "com.automacroclicker.desktop" || architecture !== "arm64" || minimumMacos !== "14.0") {
    fail("local app has unexpected bundle metadata");
  }
  process.stdout.write(`Verified local development build for ${sourceCommit}; no live native behavior was tested.\n`);
}

export function buildLocalMacosDevelopmentApp(): void {
  const unknown = process.argv.slice(2).filter((argument) => !allowedArguments.has(argument));
  if (unknown.length) fail(`unsupported arguments: ${unknown.join(", ")}`);
  if (process.argv.includes("--verify")) {
    if (process.argv.includes("--allow-dirty")) fail("--verify cannot accept non-evidence builds");
    verifyLocalMacosDevelopmentApp();
    return;
  }
  if (command("uname", ["-s"]) !== "Darwin" || command("uname", ["-m"]) !== "arm64") {
    fail("local macOS development build requires an Apple Silicon Mac");
  }
  if (process.env.GITHUB_ACTIONS === "true") fail("local development build is not a GitHub Actions release path");

  const sourceCommit = command("git", ["rev-parse", "HEAD"]);
  if (!/^[0-9a-f]{40}$/.test(sourceCommit)) fail("source commit is unavailable");
  // Every invocation invalidates the fixed current receipt; preserve the prior one separately.
  archivePreviousBuildReceipt(receipt);
  const dirty = command("git", ["status", "--porcelain", "--untracked-files=normal"]) !== "";
  if (dirty && !process.argv.includes("--allow-dirty")) {
    fail("working tree is dirty; commit changes or pass --allow-dirty for a non-evidence build");
  }
  const startConfigurationSha256 = configurationSha256();
  const startBuilderSha256 = sha256(fileURLToPath(import.meta.url));

  process.stdout.write("Building Apple Silicon local-development app (no Apple credentials)...\n");
  command("mise", ["exec", "bun@1.3.14", "--", "bun", "install", "--frozen-lockfile"]);
  command("mise", [
    "exec", "bun@1.3.14", "rust@1.88.0", "--", "bunx", "tauri", "build",
    "--target", "aarch64-apple-darwin", "--features", "macos-final-candidate",
    "--bundles", "app", "--no-sign", "--ci",
  ], {
    AMC_MACOS_BUILD_CLASS: "local-development",
    MACOSX_DEPLOYMENT_TARGET: "14.0",
  });

  const info = join(app, "Contents/Info.plist");
  if (!existsSync(info)) fail("expected app bundle was not built");
  if (realpathSync(app) !== app) fail("app bundle resolves outside its expected build path");
  const bundleIdentifier = command("plutil", ["-extract", "CFBundleIdentifier", "raw", "-o", "-", info]);
  if (bundleIdentifier !== "com.automacroclicker.desktop") fail(`unexpected bundle ID: ${bundleIdentifier}`);
  const minimumMacos = command("plutil", ["-extract", "LSMinimumSystemVersion", "raw", "-o", "-", info]);
  if (minimumMacos !== "14.0") fail(`unexpected minimum macOS version: ${minimumMacos}`);
  const executableName = command("plutil", ["-extract", "CFBundleExecutable", "raw", "-o", "-", info]);
  if (!executableName || executableName.includes("/") || executableName.includes("..")) fail("invalid bundle executable");
  const executable = join(app, "Contents/MacOS", executableName);
  if (!existsSync(executable) || command("lipo", ["-archs", executable]) !== "arm64") {
    fail("local development app must contain one Apple Silicon executable");
  }
  const buildIdentity = validateMacosBuildIdentity(
    command(executable, ["--amc-build-identity"]), "macos-local-development", sourceCommit,
  );
  inspectUnsignedOrAdHoc(app);

  mkdirSync(join(app, "Contents/Resources"), { recursive: true });
  writeFileSync(marker, `${JSON.stringify({
    buildClass: "local-development",
    capabilityGate: "macos-local-development",
    sourceCommit,
    sourceDirty: dirty,
    distributable: false,
  }, null, 2)}\n`, { mode: 0o600 });

  for (const nested of discoverNestedCode(app)) {
    inspectUnsignedOrAdHoc(nested);
    command("codesign", ["--force", "--sign", "-", "--timestamp=none", nested]);
  }
  command("codesign", [
    "--force", "--sign", "-", "--timestamp=none", "--options", "runtime",
    "--entitlements", join(repository, "src-tauri/macos/Entitlements.plist"), app,
  ]);
  command("codesign", ["--verify", "--deep", "--strict", "--verbose=2", app]);
  const signature = command("codesign", ["--display", "--verbose=4", app]);
  if (!/^Signature=adhoc$/m.test(signature) || !/^TeamIdentifier=not set$/m.test(signature)) {
    fail("app is not ad-hoc signed without a team identity");
  }
  const cdHash = signature.match(/^CDHash=([0-9a-f]+)$/m)?.[1];
  if (!cdHash) fail("ad-hoc signature has no CDHash");
  if (command("git", ["rev-parse", "HEAD"]) !== sourceCommit ||
      (!dirty && command("git", ["status", "--porcelain", "--untracked-files=normal"]) !== "")) {
    fail("source changed during the local development build");
  }
  requireExactLocalBuildMatch(configurationSha256(), startConfigurationSha256, "configuration");
  requireExactLocalBuildMatch(sha256(fileURLToPath(import.meta.url)), startBuilderSha256, "builder");

  mkdirSync(join(repository, "test-results/macos-local-development"), { recursive: true });
  writeFileSync(receipt, `${JSON.stringify({
    kind: "macosLocalDevelopmentBuild",
    evidenceType: dirty ? "non-evidence-iteration" : "development-build",
    sourceCommit,
    sourceDirty: dirty,
    buildClass: "local-development",
    capabilityGate: "macos-local-development",
    nativeCapabilities: buildIdentity.capabilityGate,
    bundleIdentifier,
    architecture: "arm64",
    minimumMacos,
    host: hostIdentity(),
    configurationSha256: startConfigurationSha256,
    builderSha256: startBuilderSha256,
    executableSha256: sha256(executable),
    markerSha256: sha256(marker),
    signature: "ad-hoc",
    teamIdentifier: null,
    cdHash,
    developerIdSigned: false,
    notarized: false,
    gatekeeperAccepted: false,
    releaseEligible: false,
  }, null, 2)}\n`, { mode: 0o600 });
  process.stdout.write(`Local development app: ${app}\nBuild receipt: ${receipt}\nNot a release artifact.\n`);
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    buildLocalMacosDevelopmentApp();
  } catch (error) {
    process.stderr.write(`Local macOS development build refused: ${(error as Error).message}\n`);
    process.exitCode = 1;
  }
}
