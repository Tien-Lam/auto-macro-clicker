import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const main = readFileSync(new URL("../../src-tauri/src/main.rs", import.meta.url), "utf8");

describe("Windows executable packaging policy", () => {
  it("selects the GUI subsystem only for non-debug Windows builds", () => {
    // Keep both guards: debug Windows builds retain their console, and other
    // platforms must not acquire a Windows-only linker attribute.
    expect(main).toMatch(
      /#!\[cfg_attr\(all\(windows, not\(debug_assertions\)\), windows_subsystem = "windows"\)\]/,
    );
    expect(main.match(/windows_subsystem\s*=/g)).toHaveLength(1);
    expect(main.indexOf("#![cfg_attr(")).toBeLessThan(main.indexOf("fn main()"));
  });

  it("preserves the non-Windows build-identity probe before launching the app", () => {
    expect(main).toMatch(
      /if std::env::args_os\(\)\.nth\(1\)\.as_deref\(\)\s*== Some\(std::ffi::OsStr::new\("--amc-build-identity"\)\)\s*\{\s*println!\("\{\}", auto_macro_clicker_lib::build_identity_json\(\)\);\s*return;\s*\}\s*auto_macro_clicker_lib::run\(\);/,
    );
  });

  it("checks and records the installed executable's GUI subsystem before launch", () => {
    const smoke = readFileSync(
      new URL("../../scripts/windows-installer-smoke.ps1", import.meta.url),
      "utf8",
    );
    expect(smoke).toContain(". (Join-Path $PSScriptRoot 'lib/windows-pe.ps1')");
    expect(smoke).toContain("$appSubsystem = Get-WindowsExecutableSubsystem -Path $appExecutable");
    const check = "Add-Check 'Application GUI subsystem' ($appSubsystem -eq 2)";
    expect(smoke).toContain(check);
    expect(smoke.indexOf("$uninstaller = Get-UninstallerPath")).toBeLessThan(
      smoke.indexOf("$appSubsystem = Get-WindowsExecutableSubsystem"),
    );
    expect(smoke.indexOf(check)).toBeLessThan(
      smoke.indexOf("$launchedProcess = Start-Process -FilePath $appExecutable"),
    );
    expect(smoke).toContain("peSubsystem = $appSubsystem");
  });
});
