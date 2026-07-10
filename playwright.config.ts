import { defineConfig, devices } from "@playwright/test";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

const localBun = path.join(
  os.homedir(),
  ".bun",
  "bin",
  process.platform === "win32" ? "bun.exe" : "bun",
);
const bun = process.env.BUN ?? (fs.existsSync(localBun) ? localBun : "bun");
const quotedBun = process.platform === "win32" ? `"${bun}"` : bun;

export default defineConfig({
  testDir: "tests/e2e",
  timeout: 30_000,
  fullyParallel: true,
  reporter: "list",
  use: {
    baseURL: "http://127.0.0.1:1420",
    trace: "on-first-retry",
  },
  webServer: {
    command: `${quotedBun} run web:dev`,
    url: "http://127.0.0.1:1420",
    reuseExistingServer: !process.env.CI,
    timeout: 60_000,
  },
  projects: [
    {
      name: "chromium",
      use: { ...devices["Desktop Chrome"] },
    },
  ],
});
