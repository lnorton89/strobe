/*
 * The site's content policy (W-08), written into every page.
 *
 * The pages carry inline scripts (the theme's first paint, Next's own data),
 * so each page's policy lists its own scripts by hash, and everything else is
 * the same for every page: where it may connect, what a worker may be, no
 * plugins, no <base>. It is a <meta> because a header cannot name a page's
 * hashes without a rule per page, and because the one file that must differ,
 * the script host (public/_headers), then has a response policy of its own
 * and no second one to be narrowed by. A <meta> cannot say `frame-ancestors`;
 * X-Frame-Options does.
 *
 * `npm run postbuild` runs this over out/ after the export.
 */

import { createHash } from "node:crypto";
import { readFileSync, readdirSync, statSync, writeFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const SCRIPT = /<script(\s[^>]*)?>([\s\S]*?)<\/script>/gi;

/** The script types a browser runs; a JSON data block is not one. */
function runs(attributes) {
  if (/\ssrc\s*=/i.test(attributes)) return false;
  const type = /\stype\s*=\s*["']?([^"'\s>]*)/i.exec(attributes)?.[1]?.toLowerCase();
  return type === undefined || type === "" || type === "text/javascript" || type === "module";
}

/** The `'sha256-...'` source of each inline script `html` carries, without repeats. */
export function inlineScriptHashes(html) {
  const hashes = new Set();
  for (const match of html.matchAll(SCRIPT)) {
    const body = match[2] ?? "";
    if (!runs(` ${match[1] ?? ""}`) || body === "") continue;
    hashes.add(`'sha256-${createHash("sha256").update(body, "utf8").digest("base64")}'`);
  }
  return [...hashes];
}

/**
 * The directives every page shares. connect-src names the site, GitHub's
 * release API and the four providers From image's "my own key" option calls
 * from the visitor's browser; worker-src is the site's own script host and the
 * blob workers of the in-browser CLIP.
 */
export const SHARED_POLICY = [
  "default-src 'self'",
  "style-src 'self' 'unsafe-inline'",
  "img-src 'self' data: blob:",
  "media-src 'self' blob:",
  "font-src 'self'",
  "connect-src 'self' https://api.github.com https://openrouter.ai https://api.anthropic.com https://api.openai.com https://generativelanguage.googleapis.com",
  "worker-src 'self' blob:",
  "object-src 'none'",
  "base-uri 'none'",
  "form-action 'self'",
];

/** The page's policy: the shared directives, and scripts from the site, wasm and exactly its inline scripts. */
export function policyFor(html) {
  const sources = ["'self'", "'wasm-unsafe-eval'", ...inlineScriptHashes(html)];
  return [`script-src ${sources.join(" ")}`, ...SHARED_POLICY].join("; ");
}

/** `html` with the policy meta first in <head>, replacing one from an earlier run. */
export function withPolicy(html) {
  const stripped = html.replace(/<meta http-equiv="Content-Security-Policy"[^>]*>/i, "");
  const meta = `<meta http-equiv="Content-Security-Policy" content="${policyFor(stripped)}"/>`;
  return stripped.replace(/<head(\s[^>]*)?>/i, (open) => `${open}${meta}`);
}

function* pages(directory) {
  for (const name of readdirSync(directory)) {
    const entry = path.join(directory, name);
    if (statSync(entry).isDirectory()) yield* pages(entry);
    else if (name.endsWith(".html")) yield entry;
  }
}

function main() {
  const out = path.join(process.cwd(), "out");
  let count = 0;
  for (const file of pages(out)) {
    const html = readFileSync(file, "utf8");
    if (!/<head[\s>]/i.test(html)) continue;
    writeFileSync(file, withPolicy(html));
    count += 1;
  }
  console.log(`csp: a script policy on ${count} page${count === 1 ? "" : "s"}`);
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) main();
