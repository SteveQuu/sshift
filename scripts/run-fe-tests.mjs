#!/usr/bin/env node
import { spawnSync } from "node:child_process";
import { mkdtempSync, readdirSync, rmSync, statSync } from "node:fs";
import { createRequire } from "node:module";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const rootDir = path.resolve(__dirname, "..");
const srcDir = path.join(rootDir, "src");

function loadEsbuild() {
  const rootReq = createRequire(import.meta.url);
  try {
    const vitePkg = rootReq.resolve("vite/package.json");
    return createRequire(vitePkg)("esbuild");
  } catch {
    return rootReq("esbuild");
  }
}

function collectFiles(dir, predicate) {
  const out = [];
  for (const entry of readdirSync(dir)) {
    const full = path.join(dir, entry);
    if (statSync(full).isDirectory()) {
      out.push(...collectFiles(full, predicate));
    } else if (predicate(entry, full)) {
      out.push(full);
    }
  }
  return out.sort((a, b) => a.localeCompare(b));
}

const testFiles = collectFiles(srcDir, (name) => /\.test\.tsx?$/.test(name));
if (testFiles.length === 0) {
  console.error("No frontend test files matching src/**/*.test.ts(x) were found.");
  process.exit(1);
}

const esbuild = loadEsbuild();
const tmpDir = mkdtempSync(path.join(os.tmpdir(), "sshift-fe-tests-"));

try {
  await esbuild.build({
    entryPoints: testFiles,
    outdir: tmpDir,
    outbase: srcDir,
    outExtension: { ".js": ".mjs" },
    bundle: true,
    platform: "node",
    format: "esm",
    target: "node22",
    sourcemap: "inline",
    alias: {
      "@": srcDir,
    },
    banner: {
      js: 'import { createRequire as __sshiftCreateRequire } from "node:module"; const require = __sshiftCreateRequire(import.meta.url);',
    },
  });

  const builtFiles = collectFiles(tmpDir, (name) => name.endsWith(".mjs"));
  const result = spawnSync(process.execPath, ["--test", ...builtFiles], {
    cwd: rootDir,
    stdio: "inherit",
  });

  if (result.error) {
    console.error(result.error);
    process.exit(1);
  }
  process.exit(result.status ?? 1);
} finally {
  rmSync(tmpDir, { recursive: true, force: true });
}
