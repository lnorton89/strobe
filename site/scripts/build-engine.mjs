/*
 * Builds the /play page's engine: crates/strobe-web compiled to wasm, with
 * its JavaScript bindings, into public/generated/engine/ (D524).
 *
 * The engine is the app's own scene player, so it is built from the
 * repository on every site build rather than committed: a committed .wasm
 * would be a second copy of the renderer that drifts from the crates.
 *
 * Needs Rust's wasm32-unknown-unknown target and wasm-bindgen-cli at the
 * version Cargo.lock pins; when either is missing it says how to get it and
 * fails, so a build cannot ship a /play page with no engine behind it.
 *
 * Runs after sync-assets (which empties public/generated/) in predev and
 * prebuild, and alone as `npm run engine`. The cargo build is `--locked`,
 * as every cargo command in CI is (D521): the engine is built from the
 * dependencies Cargo.lock names, and a lock that no longer matches the
 * manifests fails rather than being rewritten (D552).
 */

import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, statSync } from "node:fs";
import { gzipSync } from "node:zlib";
import path from "node:path";

const SITE = process.cwd();
const REPO = path.join(SITE, "..");
const OUT = path.join(SITE, "public", "generated", "engine");
const PROFILE = "release-web";
const WASM = path.join(
  REPO,
  "target",
  "wasm32-unknown-unknown",
  PROFILE,
  "strobe_web.wasm",
);

function run(command, args) {
  execFileSync(command, args, { cwd: REPO, stdio: "inherit" });
}

function fail(message) {
  console.error(`build-engine: ${message}`);
  process.exit(1);
}

/** The wasm-bindgen version Cargo.lock pins; the CLI must match it. */
function pinnedBindgen() {
  const lock = readFileSync(path.join(REPO, "Cargo.lock"), "utf8");
  const match = /name = "wasm-bindgen"\nversion = "([^"]+)"/.exec(lock);
  return match?.[1];
}

const version = pinnedBindgen();
let installed;
try {
  installed = execFileSync("wasm-bindgen", ["--version"], { encoding: "utf8" }).trim();
} catch {
  fail(
    `wasm-bindgen is not installed. Run:\n  rustup target add wasm32-unknown-unknown\n  cargo install wasm-bindgen-cli --version ${version} --locked`,
  );
}
if (version && !installed.endsWith(version)) {
  fail(
    `${installed} does not match the wasm-bindgen ${version} in Cargo.lock. Run:\n  cargo install wasm-bindgen-cli --version ${version} --locked`,
  );
}

run("cargo", [
  "build",
  "--locked",
  "-p",
  "strobe-web",
  "--target",
  "wasm32-unknown-unknown",
  "--profile",
  PROFILE,
]);
if (!existsSync(WASM)) fail(`${path.relative(REPO, WASM)} was not built`);

mkdirSync(OUT, { recursive: true });
run("wasm-bindgen", ["--target", "web", "--no-typescript", "--out-dir", OUT, WASM]);

/*
 * The size of what a visitor downloads (W-10). `wasm-opt -Oz` shrinks the
 * module further where Binaryen is installed; it is not required, so a
 * machine without it builds the same engine, a little larger. Either way the
 * size is printed and held to a budget, so growth shows up in the `site`
 * lane as a failure rather than as a slower page. Raise the budget in the
 * same change that grows the engine, saying why.
 */
const BUDGET_RAW = 1_800_000;
const BUDGET_GZIP = 650_000;
const wasm = path.join(OUT, "strobe_web_bg.wasm");
try {
  execFileSync("wasm-opt", ["-Oz", "--all-features", "-o", wasm, wasm], { stdio: "inherit" });
  console.log("build-engine: wasm-opt -Oz applied");
} catch {
  console.log("build-engine: wasm-opt is not available, the module is as wasm-bindgen wrote it");
}
const raw = statSync(wasm).size;
const gzip = gzipSync(readFileSync(wasm), { level: 9 }).length;
console.log(`build-engine: ${wasm.split(path.sep).pop()} is ${raw} bytes, ${gzip} gzipped (budget ${BUDGET_RAW} and ${BUDGET_GZIP})`);
if (raw > BUDGET_RAW || gzip > BUDGET_GZIP) {
  fail(`the engine is over its size budget (${raw} > ${BUDGET_RAW} bytes or ${gzip} > ${BUDGET_GZIP} gzipped)`);
}
