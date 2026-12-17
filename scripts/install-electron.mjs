// Electron is Ligma's engine on Linux only (src-tauri/build.rs). Its npm
// package no longer downloads Electron when installed, so this does, after
// `npm install`, on Linux
import { spawnSync } from "node:child_process";
import { createRequire } from "node:module";

if (process.platform === "linux") {
  const require = createRequire(import.meta.url);
  const result = spawnSync(process.execPath, [require.resolve("electron/install.js")], { stdio: "inherit" });
  process.exit(result.status ?? 1);
}
