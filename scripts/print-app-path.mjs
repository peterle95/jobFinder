import { existsSync } from "node:fs";
import path from "node:path";

const executable = process.platform === "win32" ? "jobfinder.exe" : "jobfinder";
const executablePath = path.resolve("src-tauri", "target", "release", executable);

if (!existsSync(executablePath)) {
  console.error(`Built executable not found: ${executablePath}`);
  process.exit(1);
}

console.log("\nBuild complete.");
console.log("Run the app:");
console.log(`  ${executablePath}`);
