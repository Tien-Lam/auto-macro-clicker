import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { describe, expect, it } from "vitest";
import baseConfig from "../../src-tauri/tauri.conf.json";
import macosConfig from "../../src-tauri/tauri.macos.conf.json";
import windowsConfig from "../../src-tauri/tauri.windows.conf.json";
import iconManifest from "../../src-tauri/icons/icon.icns.json";
import fixtureDefinition from "../fixtures/macos-release-notary-cases.json";
import securityPolicy from "../fixtures/macos-security-policy.json";
import { blockingVulnerabilities, generateMacosSecurityEvidence, isAllowedProductionDiagnostic, withoutTestModules } from "../../scripts/generate-macos-security-evidence";
import { refuseLocalDevelopmentApp, runCredentialedMacosCandidate } from "../../scripts/macos-release-candidate";
import { verifyMacosDistributionFixture } from "../../scripts/verify-macos-distribution-fixture";
import { validateMacosBuildIdentity } from "../../scripts/lib/macos-build-identity";
import {
  archivePreviousBuildReceipt,
  probeReceiptBoundLocalBuild,
  requireExactLocalBuildMatch,
  verifyLocalMacosDevelopmentApp,
} from "../../scripts/macos-local-development";
import {
  buildReleaseCommandPlan,
  createSha256Manifest,
  evaluateCredentialedCandidate,
  evaluateNotaryFixture,
  nestedCodeSigningOrder,
  parseDesignatedRequirement,
  redactSecrets,
  sha256,
  validateCredentialInputs,
  validateDesignatedRequirement,
  validateDistributionConfiguration,
  validateIcns,
  validateSystemLibraries,
  verifySha256Manifest,
  type CredentialedCandidateEvidence,
  type NotaryFixtureCase,
} from "../../scripts/lib/macos-release-contract";

const repositoryRoot = resolve(import.meta.dirname, "../..");

describe("macOS Phase 7 release contract", () => {
  it("exposes the credentialed runner without executing it during deterministic tests", () => {
    expect(runCredentialedMacosCandidate).toBeTypeOf("function");
    expect(verifyMacosDistributionFixture).toBeTypeOf("function");
    expect(generateMacosSecurityEvidence).toBeTypeOf("function");
  });
  it("allows only the compiled-constant build identity probe to print structured diagnostics", () => {
    const main = resolve(repositoryRoot, "src-tauri/src/main.rs");
    const other = resolve(repositoryRoot, "src-tauri/src/lib.rs");
    const probe = 'println!("{}", auto_macro_clicker_lib::build_identity_json());';
    expect(isAllowedProductionDiagnostic(main, probe)).toBe(true);
    expect(isAllowedProductionDiagnostic(other, probe)).toBe(false);
    expect(isAllowedProductionDiagnostic(main, 'println!("{}", runtime_macro_data);')).toBe(false);
  });
  it("leaves only top-level test modules out of the diagnostic check", () => {
    const testModule = '#[cfg(test)]\nmod tests {\n    #[test]\n    fn a() {\n        println!("{total}");\n    }\n}';
    const before = "fn before() {\n}\n";
    const after = '\nfn after() {\n    println!("{macro_data}");\n}\n';
    expect(withoutTestModules(`${before}${testModule}${after}`)).toBe(`${before}${after}`);
    expect(withoutTestModules(`${testModule}${after}${testModule}`)).toBe(after);
    for (const condition of ["all(test, windows)", 'all(test, target_os = "macos")']) {
      const platformModule = testModule.replace("cfg(test)", `cfg(${condition})`);
      expect(withoutTestModules(`${platformModule}${after}`)).toBe(after);
    }
    for (const kept of [
      testModule.replace("cfg(test)", "cfg(all(any(test, windows), unix))"),
      testModule.replace("cfg(test)", "cfg(any(windows, test))"),
      testModule.replace("cfg(test)", "cfg(not(test))"),
      testModule.replace("mod tests {", "fn helper() {"),
      testModule.replace(/^/gm, "    "),
      testModule.replace(/\}$/, ""),
      '#[cfg(test)]\nmod tests;\nfn a() {\n    println!("{macro_data}");\n}\n',
    ]) {
      expect(withoutTestModules(kept)).toBe(kept);
    }
  });

  it("keeps platform bundle configuration separate and support claims disabled", () => {
    const entitlements = readFileSync(
      resolve(repositoryRoot, "src-tauri/macos/Entitlements.plist"),
      "utf8",
    );
    expect(() =>
      validateDistributionConfiguration(baseConfig, windowsConfig, macosConfig, entitlements),
    ).not.toThrow();
    expect(windowsConfig.bundle.targets).toEqual(["nsis"]);
    expect(macosConfig.bundle.targets).toEqual(["app", "dmg"]);
  });

  it("keeps the credentialed workflow gated, immutable, and credential-free before upload", () => {
    const workflow = readFileSync(
      resolve(repositoryRoot, ".github/workflows/macos-final-candidate.yml"),
      "utf8",
    );
    expect(workflow).toContain("--features macos-final-candidate");
    expect(workflow).toContain("AMC_MACOS_CAPABILITY_GATE: macos-final-candidate");
    expect(workflow).toContain("AMC_MACOS_BUILD_CLASS: final-candidate");
    expect(workflow).toContain("promotion-manifest.json");
    expect(workflow).toContain("*.app.zip");
    expect(workflow.indexOf("Remove credentials before artifact handling")).toBeLessThan(
      workflow.indexOf("Preserve private review candidate without publishing"),
    );
    expect(workflow.match(/uses: [^\s]+@[0-9a-f]{40}/g)).toHaveLength(3);
    expect(workflow).not.toMatch(/uses: [^\s]+@v\d/);
  });

  it("refuses to promote a local-development app even before signing checks", () => {
    const app = mkdtempSync(join(tmpdir(), "amc-local-release-refusal-"));
    try {
      const resources = join(app, "Contents", "Resources");
      mkdirSync(resources, { recursive: true });
      writeFileSync(join(resources, "amc-local-development.json"), "{}\n");
      expect(() => refuseLocalDevelopmentApp(app)).toThrow(/local-development app cannot be promoted/);
    } finally {
      rmSync(app, { recursive: true, force: true });
    }
  });

  it("requires the executable's own native gate and source commit before candidate promotion", () => {
    const local = JSON.stringify({
      kind: "autoMacroClickerBuildIdentity",
      sourceCommit: "a".repeat(40),
      capabilityGate: {
        enabled: true,
        gate: "macos-local-development",
        nativeRecording: true,
        selectedWindowPlayback: true,
        globalPlayback: false,
        storageActivation: false,
      },
    });
    expect(() => validateMacosBuildIdentity(local, "macos-local-development", "a".repeat(40)))
      .not.toThrow();
    expect(() => validateMacosBuildIdentity(local, "macos-final-candidate", "a".repeat(40)))
      .toThrow(/expected macos-final-candidate safety gate/);
    expect(() => validateMacosBuildIdentity(local, "macos-local-development", "b".repeat(40)))
      .toThrow(/expected source/);
    expect(() => validateMacosBuildIdentity("not json", "macos-local-development", "a".repeat(40)))
      .toThrow(/malformed/);
  });

  it("removes stale current build receipts before a rebuild attempt", () => {
    const directory = mkdtempSync(join(tmpdir(), "amc-build-receipt-"));
    try {
      const current = join(directory, "build.json");
      writeFileSync(current, "old receipt\n");
      const previous = archivePreviousBuildReceipt(current, 42);
      expect(previous).not.toBeNull();
      expect(() => readFileSync(current)).toThrow();
      expect(readFileSync(previous!, "utf8")).toBe("old receipt\n");
    } finally {
      rmSync(directory, { recursive: true, force: true });
    }
  });

  it("rejects altered local-build evidence instead of accepting partial field matches", () => {
    expect(verifyLocalMacosDevelopmentApp).toBeTypeOf("function");
    const expected = {
      sourceCommit: "a".repeat(40),
      configurationSha256: { "mise.toml": "b".repeat(64) },
      cdHash: "c".repeat(40),
      releaseEligible: false,
    };
    expect(() => requireExactLocalBuildMatch(structuredClone(expected), expected, "receipt"))
      .not.toThrow();
    expect(() => requireExactLocalBuildMatch({ ...expected, cdHash: "d".repeat(40) }, expected, "receipt"))
      .toThrow(/receipt does not match/);
    expect(() => requireExactLocalBuildMatch({ ...expected, releaseEligible: true }, expected, "receipt"))
      .toThrow(/receipt does not match/);
    expect(() => requireExactLocalBuildMatch({ ...expected, extra: "unreviewed" }, expected, "receipt"))
      .toThrow(/receipt does not match/);
  });

  it("does not execute the app identity probe before receipt-bound hashes match", () => {
    const expected = {
      sourceCommit: "a".repeat(40),
      executableSha256: "b".repeat(64),
      markerSha256: "c".repeat(64),
      cdHash: "d".repeat(40),
    };
    let called = false;
    const probe = () => {
      called = true;
      return JSON.stringify({
        kind: "autoMacroClickerBuildIdentity",
        sourceCommit: expected.sourceCommit,
        capabilityGate: {
          enabled: true,
          gate: "macos-local-development",
          nativeRecording: true,
          selectedWindowPlayback: true,
          globalPlayback: false,
          storageActivation: false,
        },
      });
    };
    expect(() => probeReceiptBoundLocalBuild({ ...expected, executableSha256: "e".repeat(64) }, expected, probe))
      .toThrow(/executableSha256 does not match/);
    expect(called).toBe(false);
    expect(probeReceiptBoundLocalBuild(expected, expected, probe).sourceCommit).toBe(expected.sourceCommit);
    expect(called).toBe(true);
  });

  it("binds the generated ICNS to canonical artwork and required desktop sizes", () => {
    const source = readFileSync(resolve(repositoryRoot, "src-tauri/icons/app-icon.svg"));
    const icon = readFileSync(resolve(repositoryRoot, "src-tauri/icons/icon.icns"));
    const runtimeFallback = readFileSync(resolve(repositoryRoot, "src-tauri/icons/icon.png"));
    expect(iconManifest).toMatchObject({
      schemaVersion: 1,
      generator: "@tauri-apps/cli icon",
      generatorVersion: "2.11.4",
      source: "app-icon.svg",
      output: "icon.icns",
    });
    expect(sha256(source.toString("utf8").replace(/\r\n/g, "\n"))).toBe(
      iconManifest.sourceSha256,
    );
    expect(sha256(icon)).toBe(iconManifest.outputSha256);
    expect(sha256(runtimeFallback)).toBe(iconManifest.runtimeFallbackSha256);
    expect(validateIcns(icon)).toEqual(expect.arrayContaining(["ic07", "ic08", "ic09", "ic10"]));
  });

  it("signs nested code deepest-first without using codesign --deep for signing", () => {
    const app = resolve("/stage/Auto Macro Clicker.app");
    const helper = resolve(app, "Contents/Helpers/helper");
    const nestedApp = resolve(app, "Contents/PlugIns/Observer.app");
    const nestedExecutable = resolve(nestedApp, "Contents/MacOS/observer");
    expect(nestedCodeSigningOrder(app, [helper, nestedApp, nestedExecutable])).toEqual([
      nestedExecutable,
      helper,
      nestedApp,
    ]);

    const plan = buildReleaseCommandPlan({
      appPath: app,
      dmgPath: "/stage/Auto Macro Clicker.dmg",
      entitlementsPath: "/repo/src-tauri/macos/Entitlements.plist",
      identity: "Developer ID Application: Example (ABCDEFGHIJ)",
      keychainProfile: "notary-profile",
      keychainPath: "/private/tmp/private-notary.keychain-db",
      nestedCodePaths: [helper, nestedApp, nestedExecutable],
    });
    const signing = plan.filter((entry) => entry.program === "codesign" && entry.args.includes("--sign"));
    expect(signing.map((entry) => entry.args[entry.args.length - 1])).toEqual([
      nestedExecutable,
      helper,
      nestedApp,
      app,
      "/stage/Auto Macro Clicker.dmg",
    ]);
    expect(signing.every((entry) => !entry.args.includes("--deep"))).toBe(true);
    expect(signing.slice(0, -1).every((entry) => entry.args.includes("runtime"))).toBe(true);
    expect(signing.every((entry) => entry.args.includes("--keychain"))).toBe(true);
    const nestedSigning = plan.filter((entry) => entry.purpose === "sign nested code");
    const appSigning = plan.find((entry) => entry.purpose === "sign application bundle");
    expect(nestedSigning.every((entry) => !entry.args.includes("--entitlements"))).toBe(true);
    expect(appSigning?.args).toContain("--entitlements");
    expect(plan.some((entry) => entry.purpose === "submit and poll notarization")).toBe(true);
    expect(plan.some((entry) => entry.purpose === "validate notarization ticket")).toBe(true);
    expect(JSON.stringify(plan.map((entry) => entry.redactedArgs))).not.toContain("notary-profile");
    expect(JSON.stringify(plan.map((entry) => entry.redactedArgs))).not.toContain("private-notary");
  });

  it("rejects signing paths that escape the staged app", () => {
    expect(() => nestedCodeSigningOrder("/stage/App.app", ["/stage/Other.app"])).toThrow(
      "escapes the app bundle",
    );
  });

  it("accepts only a matching Developer ID identity and keychain profile reference", () => {
    expect(() =>
      validateCredentialInputs(
        "Developer ID Application: Example Company (ABCDEFGHIJ)",
        "auto-macro-clicker-notary",
        "ABCDEFGHIJ",
      ),
    ).not.toThrow();
    expect(() => validateCredentialInputs("-", "profile", "ABCDEFGHIJ")).toThrow(
      "Developer ID Application",
    );
    expect(() =>
      validateCredentialInputs(
        "Developer ID Application: Example Company (ABCDEFGHIJ)",
        "raw password with spaces",
        "ABCDEFGHIJ",
      ),
    ).toThrow("keychain profile name");
  });

  it("covers every simulated notary failure without making fixtures releasable", () => {
    expect(fixtureDefinition.schemaVersion).toBe(1);
    const results = fixtureDefinition.cases.map((entry) =>
      evaluateNotaryFixture(entry as NotaryFixtureCase),
    );
    expect(results.map((result) => result.outcome)).toEqual([
      "simulatedAccepted",
      "rejected",
      "timedOut",
      "malformedResponse",
      "artifactMismatch",
      "missingTicket",
      "cachedResultRefused",
    ]);
    expect(results.every((result) => !result.candidateReadyForFinalValidation)).toBe(true);
    expect(results.every((result) => !result.releaseEligible)).toBe(true);
    expect(results.every((result) => result.finalPhaseIssue === "TIE-265")).toBe(true);
  });

  it("requires all exact live evidence while still reserving release approval", () => {
    const evidence: CredentialedCandidateEvidence = {
      schemaVersion: 1,
      evidenceType: "credentialedLive",
      sourceCommit: "a".repeat(40),
      sourceTreeClean: true,
      bundleIdentifier: "com.automacroclicker.desktop",
      minimumSystemVersion: "14.0",
      architectures: ["arm64"],
      identityClass: "developerId",
      expectedTeamIdentifier: "ABCDEFGHIJ",
      observedTeamIdentifier: "ABCDEFGHIJ",
      hardenedRuntime: true,
      entitlements: [],
      nestedCodeVerified: true,
      designatedRequirementVerified: true,
      systemLibrariesOnly: true,
      privateMaterialBundled: false,
      checksumVerified: true,
      notaryResponseSource: "currentProcess",
      notaryStatus: "Accepted",
      notarySubmissionId: "00000000-0000-4000-8000-000000000001",
      submittedArtifactSha256: "b".repeat(64),
      verifiedArtifactSha256: "b".repeat(64),
      stapledArtifactSha256: "c".repeat(64),
      copiedArtifactSha256: "c".repeat(64),
      checksumArtifactSha256: "c".repeat(64),
      stapleValidated: true,
      gatekeeperAccepted: true,
      secretsLeaked: false,
    };
    expect(evaluateCredentialedCandidate(evidence)).toEqual({
      candidateReadyForFinalValidation: true,
      releaseEligible: false,
      finalPhaseIssue: "TIE-265",
      failures: [],
    });
    expect(
      evaluateCredentialedCandidate({ ...evidence, evidenceType: "credentialedLive", notaryResponseSource: "cache" }),
    ).toMatchObject({ candidateReadyForFinalValidation: false, releaseEligible: false });

    const unsafeVariants: Array<[Partial<CredentialedCandidateEvidence>, string]> = [
      [{ sourceCommit: "short" }, "source commit is not exact"],
      [{ sourceTreeClean: false }, "source tree is dirty"],
      [{ identityClass: "development" }, "Developer ID identity missing"],
      [{ observedTeamIdentifier: "ZZZZZZZZZZ" }, "team identity mismatch"],
      [{ hardenedRuntime: false }, "hardened runtime missing"],
      [{ entitlements: ["com.apple.security.get-task-allow"] }, "unexpected entitlements present"],
      [{ nestedCodeVerified: false }, "nested code is unverified"],
      [{ designatedRequirementVerified: false }, "designated requirement is unverified"],
      [{ systemLibrariesOnly: false }, "non-system linked library detected"],
      [{ privateMaterialBundled: true }, "private material is bundled"],
      [{ checksumVerified: false }, "checksum is unverified"],
      [{ notaryStatus: "Invalid" }, "notarization not accepted"],
      [{ verifiedArtifactSha256: "c".repeat(64) }, "artifact digest mismatch"],
      [{ copiedArtifactSha256: "d".repeat(64) }, "final artifact digest mismatch"],
      [{ checksumArtifactSha256: "d".repeat(64) }, "final artifact digest mismatch"],
      [{ stapleValidated: false }, "notarization ticket missing"],
      [{ gatekeeperAccepted: false }, "Gatekeeper assessment failed"],
      [{ secretsLeaked: true }, "secret leakage detected"],
    ];
    for (const [override, expectedFailure] of unsafeVariants) {
      expect(evaluateCredentialedCandidate({ ...evidence, ...override }).failures).toContain(
        expectedFailure,
      );
    }
  });

  it("redacts every supplied secret without changing ordinary evidence", () => {
    const text = "identity=secret-identity profile=profile-token status=Accepted";
    expect(redactSecrets(text, ["secret-identity", "profile-token"])).toBe(
      "identity=<redacted> profile=<redacted> status=Accepted",
    );
  });

  it("creates exact checksums and refuses artifact substitution", () => {
    const entries = [{ name: "Auto Macro Clicker_1.1.0_aarch64.dmg", sha256: "a".repeat(64) }];
    const manifest = createSha256Manifest(entries);
    expect(manifest).toBe(`${"a".repeat(64)}  Auto Macro Clicker_1.1.0_aarch64.dmg\n`);
    expect(() => verifySha256Manifest(manifest, entries)).not.toThrow();
    expect(() =>
      verifySha256Manifest(manifest, [{ ...entries[0], sha256: "b".repeat(64) }]),
    ).toThrow("checksum manifest mismatch");
    expect(() => createSha256Manifest([{ name: "../escape.dmg", sha256: "a".repeat(64) }])).toThrow(
      "safe basename",
    );
  });

  it("binds Developer ID requirements and linked code to reviewed system paths", () => {
    expect(
      parseDesignatedRequirement(
        'Executable=/private/tmp/random/App.app/Contents/MacOS/App\ndesignated => identifier "com.automacroclicker.desktop" and anchor apple generic',
      ),
    ).toBe(
      'designated => identifier "com.automacroclicker.desktop" and anchor apple generic',
    );
    expect(() => parseDesignatedRequirement("Executable=/tmp/App.app")).toThrow(
      "does not contain a designated requirement",
    );
    expect(() =>
      validateDesignatedRequirement(
        'designated => identifier "com.automacroclicker.desktop" and anchor apple generic and certificate leaf[subject.OU] = "ABCDEFGHIJ"',
        "com.automacroclicker.desktop",
        "ABCDEFGHIJ",
      ),
    ).not.toThrow();
    expect(() =>
      validateDesignatedRequirement(
        'designated => identifier "com.example.substitute" and anchor apple generic',
        "com.automacroclicker.desktop",
        "ABCDEFGHIJ",
      ),
    ).toThrow("does not bind");
    expect(() =>
      validateSystemLibraries(
        ["/System/Library/Frameworks/AppKit.framework/Versions/C/AppKit", "/usr/lib/libSystem.B.dylib"],
        securityPolicy.allowedSystemLibraryPrefixes,
      ),
    ).not.toThrow();
    expect(() =>
      validateSystemLibraries(["/tmp/injected.dylib"], securityPolicy.allowedSystemLibraryPrefixes),
    ).toThrow("non-system");
  });

  it("keeps every reviewed advisory explicit and every privacy support claim disabled", () => {
    expect(securityPolicy.schemaVersion).toBe(1);
    expect(new Set(securityPolicy.advisories.map((entry) => entry.id)).size).toBe(
      securityPolicy.advisories.length,
    );
    expect(securityPolicy.advisories.some((entry) => entry.targetReachable)).toBe(true);
    expect(securityPolicy.advisories.some((entry) => !entry.targetReachable)).toBe(true);
    const found = (id: string, version: string) => ({
      vulnerabilities: { found: true, count: 1, list: [{ advisory: { id }, package: { name: "zbus", version } }] }, warnings: {},
    });
    const blocking = (id: string, version: string, reachable = false) => blockingVulnerabilities(found(id, version), securityPolicy.advisories, () => reachable);
    expect(blocking("RUSTSEC-2026-0724", "5.17.0")).toEqual([]);
    expect(blocking("RUSTSEC-2026-0724", "5.17.0", true)).toEqual(["RUSTSEC-2026-0724 in zbus 5.17.0"]);
    expect(blocking("RUSTSEC-2026-0724", "5.18.0")).toHaveLength(1);
    expect(blocking("RUSTSEC-2026-9999", "5.17.0")).toHaveLength(1);
    expect(securityPolicy.licensePolicy).toMatchObject({
      sourceNoticeExpressions: ["MPL-2.0"],
      finalLegalApprovalIssue: "TIE-265",
    });
    expect(new Set(securityPolicy.licensePolicy.allowedExpressions).size).toBe(
      securityPolicy.licensePolicy.allowedExpressions.length,
    );
    expect(securityPolicy.privacy).toMatchObject({
      telemetryEnabled: false,
      crashReportingEnabled: false,
      recordingsRemainLocal: true,
    });
  });
});
