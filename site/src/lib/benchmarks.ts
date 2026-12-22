/*
 * The frame times the home page shows, read from README.md's performance table at
 * build time: the newest measurement of each scene on each machine, which
 * docs/BENCHMARKS.md records with its date and build.
 *
 * D526 took a hand-copied stats band off the home page because such numbers drift
 * from the evidence, and the October sweep that replaced it was later measured
 * at a fraction of its own figures (D1174). Reading the README's table keeps one
 * public copy, and a table that stops matching fails the build.
 */

import { readFileSync } from "node:fs";
import path from "node:path";

export type FrameTime = {
  /** The hardware, as the README names it. */
  machine: string;
  /** The scene's folder name without `.synScene`. */
  slug: string;
  /** `1920x1080`. */
  size: string;
  /** Mean ms per frame. */
  ms: number;
};

/** A refresh at 60 Hz, in milliseconds. */
export const FRAME_BUDGET_MS = 1000 / 60;

/** Finds the README's table. Exported for testing. */
export function parseFrameTimes(markdown: string): FrameTime[] {
  const start = markdown.indexOf("| Machine | Scene | Size | Frame |");
  if (start < 0) throw new Error("README.md has no frame-time table");
  const rows: FrameTime[] = [];
  for (const line of markdown.slice(start).split(/\r?\n/).slice(2)) {
    if (!line.startsWith("|")) break;
    const row = /^\| ([^|]+) \| (\d\d-[\w-]+) \| (\d+x\d+) \| ([\d.]+) ms\b/.exec(line);
    if (!row) throw new Error(`README.md's frame-time table has a row this cannot read: ${line}`);
    rows.push({ machine: row[1].trim(), slug: row[2], size: row[3], ms: Number(row[4]) });
  }
  if (rows.length === 0) throw new Error("README.md's frame-time table is empty");
  return rows;
}

export function readFrameTimes(): FrameTime[] {
  return parseFrameTimes(readFileSync(path.join(process.cwd(), "..", "README.md"), "utf8"));
}
