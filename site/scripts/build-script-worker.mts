/*
 * Writes the /play page's script host as a file of its own,
 * public/generated/script-worker.js (W-08).
 *
 * The host evaluates a scene's script.js, so it needs `eval`, which the
 * pages' policy does not give (a Blob worker inherits its page's policy).
 * A worker started from a URL has the policy of its own response instead,
 * and public/_headers gives this file one that allows eval and no network at
 * all. The file is the source of `workerMain` itself, called, so there is one
 * script host and the unit tests run the same function.
 *
 * Runs in predev and prebuild after sync-assets, which empties
 * public/generated/, and alone as `npm run script-worker`.
 */

import { mkdirSync, writeFileSync } from "node:fs";
import path from "node:path";
import { workerMain } from "../src/lib/play/script-worker";

const OUT = path.join(process.cwd(), "public", "generated");
mkdirSync(OUT, { recursive: true });
// The transpiler may wrap names in a helper; the file stands alone, so it
// carries the helper as a no-op.
const source = `var __name = (target) => target;\n(${workerMain.toString()})();\n`;
writeFileSync(path.join(OUT, "script-worker.js"), source);
console.log(`script-worker: ${source.length} bytes`);
