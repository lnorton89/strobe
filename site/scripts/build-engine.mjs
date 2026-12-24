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
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, renameSync, rmSync, statSync, writeFileSync } from "node:fs";
import { gzipSync } from "node:zlib";
import os from "node:os";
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

/*
 * A panic's message names the source file it came from, and for a dependency
 * or the standard library that is a full path on the machine that built it:
 * under the builder's home folder, so the module every visitor downloads
 * would carry the account name of whoever deployed (D1198). rustc is told to
 * write the home folder as `~` and the checkout as `strobe`, in the wasm
 * target's flags only, added to whatever .cargo/config.toml sets. The check
 * after the build fails if either is still in the module, as it would be with
 * RUSTFLAGS set in the environment, which replaces these.
 */
const PRIVATE_PATHS = [
  [os.homedir(), "~"],
  [REPO, "strobe"],
];
const remap = PRIVATE_PATHS.map(([from, to]) => JSON.stringify(`--remap-path-prefix=${from}=${to}`));

run("cargo", [
  "build",
  "--locked",
  "-p",
  "strobe-web",
  "--target",
  "wasm32-unknown-unknown",
  "--profile",
  PROFILE,
  "--config",
  `target.wasm32-unknown-unknown.rustflags=[${remap.join(", ")}]`,
]);
if (!existsSync(WASM)) fail(`${path.relative(REPO, WASM)} was not built`);

rmSync(OUT, { recursive: true, force: true });
mkdirSync(OUT, { recursive: true });
run("wasm-bindgen", ["--target", "web", "--no-typescript", "--out-dir", OUT, WASM]);

for (const name of ["strobe_web_bg.wasm", "strobe_web.js"]) {
  const built = readFileSync(path.join(OUT, name)).toString("latin1").toLowerCase();
  for (const [from] of PRIVATE_PATHS) {
    // Either separator: rustc joins a Windows prefix to a `/` path as it is.
    const found = [from, from.replaceAll("\\", "/")].some((spelling) => built.includes(spelling.toLowerCase()));
    if (found) {
      fail(`${name} holds this machine's path ${from}; unset RUSTFLAGS so the build can leave it out`);
    }
  }
}

/*
 * The size of what a visitor downloads (W-10). `wasm-opt -Oz` shrinks the
 * module further; outside CI it is optional, so a machine without it builds
 * the same engine, a little larger. Either way the
 * size is printed and held to a budget, so growth shows up in the `site`
 * lane as a failure rather than as a slower page. Raise the budget in the
 * same change that grows the engine, saying why. Last raised from 680,000
 * gzipped for the ear that tells music from a room (D1227) and finds the bar
 * line in a song's sections (D1233).
 */
const BUDGET_RAW = 1_620_000;
const BUDGET_GZIP = 690_000;
const wasm = path.join(OUT, "strobe_web_bg.wasm");
// Binaryen is a pinned devDependency (package-lock.json), so `npm ci` brings
// the same wasm-opt everywhere. In CI it must run, or the budget below would
// measure a module nobody ships.
// The features the compiler's output uses and every browser we support has.
// Not --all-features: that lets Binaryen write imports in a form
// (compact imports) browsers do not read yet.
const FEATURES = [
  "--enable-bulk-memory",
  "--enable-sign-ext",
  "--enable-nontrapping-float-to-int",
  "--enable-mutable-globals",
  "--enable-multivalue",
  "--enable-reference-types",
];
const WASM_OPT = path.join(SITE, "node_modules", "binaryen", "bin", "wasm-opt");
try {
  execFileSync(process.execPath, [WASM_OPT, "-Oz", ...FEATURES, "-o", wasm, wasm], { stdio: "inherit" });
  console.log("build-engine: wasm-opt -Oz applied");
} catch (caught) {
  if (process.env.CI) fail(`wasm-opt did not run, so the size budget would not measure the shipped module: ${caught}`);
  console.log("build-engine: wasm-opt is not available (npm ci installs it), the module is as wasm-bindgen wrote it");
}
const raw = statSync(wasm).size;
const gzip = gzipSync(readFileSync(wasm), { level: 9 }).length;
console.log(`build-engine: ${wasm.split(path.sep).pop()} is ${raw} bytes, ${gzip} gzipped (budget ${BUDGET_RAW} and ${BUDGET_GZIP})`);
if (raw > BUDGET_RAW || gzip > BUDGET_GZIP) {
  fail(`the engine is over its size budget (${raw} > ${BUDGET_RAW} bytes or ${gzip} > ${BUDGET_GZIP} gzipped)`);
}

/*
 * The two files go in a folder named by what is in them (D1344), and
 * next.config.ts gives the page that name. They only work as a pair, and with
 * fixed names a visitor who came during a deploy could be served one of each.
 */
const FILES = ["strobe_web.js", "strobe_web_bg.wasm"];
const hash = createHash("sha256");
for (const name of FILES) hash.update(readFileSync(path.join(OUT, name)));
const build = hash.digest("hex").slice(0, 16);
mkdirSync(path.join(OUT, build));
for (const name of FILES) renameSync(path.join(OUT, name), path.join(OUT, build, name));
writeFileSync(path.join(OUT, "build.json"), `${JSON.stringify({ build })}\n`);
console.log(`build-engine: written to generated/engine/${build}/`);
