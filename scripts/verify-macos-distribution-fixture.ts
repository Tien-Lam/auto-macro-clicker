import { mkdtempSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import {
  MACOS_RELEASE_POLICY,
  artifactBasename,
  createSha256Manifest,
  sha256,
  validateDistributionConfiguration,
  validateIcns,
  validateSystemLibraries,
  verifySha256Manifest,
} from "./lib/macos-release-contract";
import { discoverMachOFiles, discoverNestedCode } from "./macos-release-candidate";

type Check = { name: string; passed: true; detail: string };

function fail(message: string): never {
  throw new Error(message);
}

function argument(name: string): string {
  const index = process.argv.indexOf(name);
  if (index < 0 || !process.argv[index + 1]) fail(`missing required ${name} argument`);
  return process.argv[index + 1];
}

function optionalArgument(name: string): string | null {
  const index = process.argv.indexOf(name);
  return index >= 0 && process.argv[index + 1] ? process.argv[index + 1] : null;
}

function resolveDmgArgument(): string {
  const explicit = optionalArgument("--dmg");
  const directory = optionalArgument("--dmg-dir");
  if (Boolean(explicit) === Boolean(directory)) fail("provide exactly one of --dmg or --dmg-dir");
  if (explicit) return resolve(explicit);
  const resolvedDirectory = resolve(directory!);
  const candidates = readdirSync(resolvedDirectory)
    .filter((name) => /^Auto Macro Clicker_.+_aarch64\.dmg$/.test(name))
    .sort();
  if (candidates.length !== 1) fail("DMG directory must contain exactly one Apple Silicon candidate");
  return join(resolvedDirectory, candidates[0]);
}

function run(program: string, args: string[], purpose: string, allowFailure = false) {
  const result = spawnSync(program, args, { encoding: "utf8", env: { ...process.env, LC_ALL: "C", LANG: "C" } });
  if (result.error) fail(`${purpose} could not start: ${result.error.message}`);
  if (!allowFailure && result.status !== 0) {
    fail(`${purpose} failed with exit ${String(result.status)}\n${result.stdout ?? ""}\n${result.stderr ?? ""}`.trim());
  }
  return { status: result.status ?? -1, stdout: result.stdout ?? "", stderr: result.stderr ?? "" };
}

function plistValue(path: string, key: string): string {
  return run("plutil", ["-extract", key, "raw", "-o", "-", path], `read ${key}`).stdout.trim();
}

function fileSha256(path: string): string {
  return sha256(readFileSync(path));
}

function linkedLibraries(executablePath: string): string[] {
  return run("otool", ["-L", executablePath], "inspect linked libraries").stdout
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

function assertUnsignedOrAdHoc(path: string): "unsigned" | "adHoc" {
  const result = run("codesign", ["--display", "--verbose=4", path], "inspect fixture signature", true);
  const output = `${result.stdout}\n${result.stderr}`;
  if (/(?:^|\n)Authority=/.test(output)) fail("fixture unexpectedly has a certificate authority");
  if (/(?:^|\n)TeamIdentifier=(?!not set)/.test(output)) fail("fixture unexpectedly has a signing team");
  if (result.status === 0) {
    if (!/(?:^|\n)Signature=adhoc/.test(output)) fail("fixture has an unknown non-certificate signature");
    return "adHoc";
  }
  if (!output.includes("code object is not signed at all")) fail("unable to establish fixture signature state");
  return "unsigned";
}

function signatureDetails(path: string): string {
  const result = run("codesign", ["--display", "--verbose=4", path], "inspect ad-hoc signature");
  return `${result.stdout}\n${result.stderr}`;
}

export function verifyMacosDistributionFixture(): void {
  if (process.platform !== "darwin") fail("macOS distribution fixture verification requires Darwin");
  const sourceApp = resolve(argument("--app"));
  const sourceDmg = resolveDmgArgument();
  const output = resolve(argument("--output"));
  const repositoryRoot = resolve(dirname(fileURLToPath(import.meta.url)), "..");
  const sourceCommit = run(
    "git",
    ["-C", repositoryRoot, "rev-parse", "HEAD"],
    "resolve fixture source",
  ).stdout.trim();
  if (!/^[0-9a-f]{40}$/.test(sourceCommit)) fail("fixture source commit is not exact");
  if (
    run(
      "git",
      ["-C", repositoryRoot, "status", "--porcelain", "--untracked-files=all"],
      "verify clean fixture source",
    ).stdout.trim()
  ) {
    fail("distribution fixture evidence requires a clean source tree");
  }
  const work = mkdtempSync(join(tmpdir(), "auto-macro-clicker-distribution-"));
  const mount = join(work, "mount");
  const adHocApp = join(work, basename(sourceApp));
  let mounted = false;
  const checks: Check[] = [];
  const check = (name: string, condition: boolean, detail: string): void => {
    if (!condition) fail(`${name}: ${detail}`);
    checks.push({ name, passed: true, detail });
  };

  try {
    const baseConfig = JSON.parse(readFileSync(join(repositoryRoot, "src-tauri/tauri.conf.json"), "utf8"));
    const windowsConfig = JSON.parse(readFileSync(join(repositoryRoot, "src-tauri/tauri.windows.conf.json"), "utf8"));
    const macosConfig = JSON.parse(readFileSync(join(repositoryRoot, "src-tauri/tauri.macos.conf.json"), "utf8"));
    const securityPolicy = JSON.parse(
      readFileSync(join(repositoryRoot, "tests/fixtures/macos-security-policy.json"), "utf8"),
    ) as { allowedSystemLibraryPrefixes: string[] };
    const entitlementsPath = join(repositoryRoot, "src-tauri", MACOS_RELEASE_POLICY.entitlementsPath);
    const entitlementsPlist = readFileSync(entitlementsPath, "utf8");
    validateDistributionConfiguration(baseConfig, windowsConfig, macosConfig, entitlementsPlist);
    checks.push({ name: "platform configuration", passed: true, detail: "Windows NSIS and macOS app/DMG configuration are isolated." });

    const infoPlist = join(sourceApp, "Contents", "Info.plist");
    const bundleIdentifier = plistValue(infoPlist, "CFBundleIdentifier");
    const minimumSystemVersion = plistValue(infoPlist, "LSMinimumSystemVersion");
    const version = plistValue(infoPlist, "CFBundleShortVersionString");
    const executable = plistValue(infoPlist, "CFBundleExecutable");
    check("safe executable name", artifactBasename(executable) === executable, executable);
    const executablePath = join(sourceApp, "Contents", "MacOS", executable);
    const architectures = run("lipo", ["-archs", executablePath], "inspect fixture architecture").stdout.trim().split(/\s+/).sort();
    check("bundle identifier", bundleIdentifier === MACOS_RELEASE_POLICY.bundleIdentifier, bundleIdentifier);
    check("minimum system version", minimumSystemVersion === MACOS_RELEASE_POLICY.minimumSystemVersion, minimumSystemVersion);
    check("Apple Silicon fixture", architectures.join(",") === MACOS_RELEASE_POLICY.releaseArchitecture, architectures.join(","));
    check(
      "disk image artifact name",
      basename(sourceDmg) === `Auto Macro Clicker_${version}_aarch64.dmg`,
      basename(sourceDmg),
    );
    const machOFiles = discoverMachOFiles(sourceApp);
    check("main executable inventory", machOFiles.includes(executablePath), executablePath);
    const systemLibraries = [...new Set(machOFiles.flatMap((path) => linkedLibraries(path)))].sort();
    validateSystemLibraries(systemLibraries, securityPolicy.allowedSystemLibraryPrefixes);
    checks.push({
      name: "system-only linked libraries",
      passed: true,
      detail: `${systemLibraries.length} unique system framework/library link(s) across ${machOFiles.length} Mach-O file(s)`,
    });

    const bundleIcon = join(sourceApp, "Contents", "Resources", "icon.icns");
    const checkedInIcon = join(repositoryRoot, "src-tauri/icons/icon.icns");
    validateIcns(readFileSync(bundleIcon));
    check("bundle icon", fileSha256(bundleIcon) === fileSha256(checkedInIcon), fileSha256(bundleIcon));
    check("no private material", collectForbiddenMaterial(sourceApp).length === 0, "No credential, profile, certificate, or private-key file is bundled.");
    const originalIdentity = assertUnsignedOrAdHoc(sourceApp);
    checks.push({ name: "unsigned fixture identity", passed: true, detail: originalIdentity });

    const nestedCode = discoverNestedCode(sourceApp);
    checks.push({ name: "nested code inventory", passed: true, detail: `${nestedCode.length} nested code item(s)` });
    run("hdiutil", ["verify", sourceDmg], "verify disk image structure");
    mkdirSync(mount);
    run("hdiutil", ["attach", "-readonly", "-nobrowse", "-mountpoint", mount, sourceDmg], "mount disk image read-only");
    mounted = true;
    const mountedApp = join(mount, basename(sourceApp));
    const mountedInfo = join(mountedApp, "Contents", "Info.plist");
    const mountedExecutable = join(mountedApp, "Contents", "MacOS", executable);
    check("disk image app metadata", fileSha256(mountedInfo) === fileSha256(infoPlist), "Info.plist matches the built app.");
    check("disk image app executable", fileSha256(mountedExecutable) === fileSha256(executablePath), "Executable matches the built app.");
    check("Applications link", run("test", ["-L", join(mount, "Applications")], "inspect Applications link", true).status === 0, "DMG contains an Applications symlink.");
    run("hdiutil", ["detach", mount], "detach disk image");
    mounted = false;

    run("ditto", [sourceApp, adHocApp], "stage ad-hoc fixture");
    const adHocNested = discoverNestedCode(adHocApp);
    for (const path of adHocNested) {
      run("codesign", ["--force", "--sign", "-", "--options", "runtime", "--timestamp=none", path], "apply nested ad-hoc hardened signature");
      const details = signatureDetails(path);
      check(
        "nested ad-hoc identity and runtime",
        /(?:^|\n)Signature=adhoc/.test(details) &&
          !/(?:^|\n)Authority=/.test(details) &&
          /flags=0x[0-9a-f]+\([^)]*\bruntime\b[^)]*\)/i.test(details),
        "Nested code is ad-hoc, hardened, and has no certificate authority.",
      );
      const nestedEntitlementsResult = run(
        "codesign",
        ["--display", "--entitlements", ":-", path],
        "inspect nested ad-hoc entitlements",
      );
      check(
        "nested empty entitlements",
        !/<key>/.test(`${nestedEntitlementsResult.stdout}\n${nestedEntitlementsResult.stderr}`),
        "Nested code has no entitlement key.",
      );
    }
    run("codesign", ["--force", "--sign", "-", "--options", "runtime", "--timestamp=none", "--entitlements", entitlementsPath, adHocApp], "apply app ad-hoc hardened signature");
    run("codesign", ["--verify", "--deep", "--strict", "--verbose=4", adHocApp], "verify ad-hoc fixture");
    const adHocDetails = signatureDetails(adHocApp);
    check("ad-hoc identity", /(?:^|\n)Signature=adhoc/.test(adHocDetails) && !/(?:^|\n)Authority=/.test(adHocDetails), "No certificate authority is present.");
    check("ad-hoc hardened runtime", /flags=0x[0-9a-f]+\([^)]*\bruntime\b[^)]*\)/i.test(adHocDetails), "The runtime flag is present.");
    const adHocEntitlementsResult = run("codesign", ["--display", "--entitlements", ":-", adHocApp], "inspect ad-hoc entitlements");
    const adHocEntitlements = `${adHocEntitlementsResult.stdout}\n${adHocEntitlementsResult.stderr}`;
    check("empty entitlements", !/<key>/.test(adHocEntitlements), "No entitlement key is present.");

    checks.push({ name: "clean exact source", passed: true, detail: sourceCommit });
    const dmgSha256 = fileSha256(sourceDmg);
    const checksumManifest = createSha256Manifest([{ name: basename(sourceDmg), sha256: dmgSha256 }]);
    verifySha256Manifest(checksumManifest, [{ name: basename(sourceDmg), sha256: fileSha256(sourceDmg) }]);
    const checksumPath = join(dirname(output), "SHA256SUMS");
    mkdirSync(dirname(output), { recursive: true });
    writeFileSync(checksumPath, checksumManifest, { mode: 0o600 });
    const receipt = {
      schemaVersion: 1,
      evidenceType: "unsignedAndAdHocFixture",
      sourceCommit,
      bundleIdentifier,
      version,
      minimumSystemVersion,
      architectures,
      nestedCode: nestedCode.map((path) => path.slice(sourceApp.length + 1)),
      linkedSystemLibraries: systemLibraries,
      machOFilesInspected: machOFiles.map((path) => path.slice(sourceApp.length + 1)),
      app: { name: basename(sourceApp), executableSha256: fileSha256(executablePath) },
      dmg: { name: basename(sourceDmg), sha256: dmgSha256 },
      checksumManifest: { name: basename(checksumPath), sha256: sha256(checksumManifest), verified: true },
      checks,
      supportClaims: {
        macosSupported: false,
        intelSupported: false,
        developerIdSigned: false,
        notarized: false,
        gatekeeperAccepted: false,
        cleanUserInstalled: false,
        publishable: false,
      },
      candidateReadyForFinalValidation: false,
      releaseEligible: false,
      finalPhaseIssue: MACOS_RELEASE_POLICY.finalPhaseIssue,
    };
    writeFileSync(output, `${JSON.stringify(receipt, null, 2)}\n`, { mode: 0o600 });
    process.stdout.write(`Verified unsigned/ad-hoc macOS distribution fixtures for ${sourceCommit}.\n`);
  } finally {
    if (mounted) run("hdiutil", ["detach", "-force", mount], "force-detach disk image", true);
    rmSync(work, { recursive: true, force: true });
  }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    verifyMacosDistributionFixture();
  } catch (error) {
    process.stderr.write(`macOS distribution fixture refused: ${(error as Error).message}\n`);
    process.exitCode = 1;
  }
}
