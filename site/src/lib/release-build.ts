/*
 * The build's answer about the current release, for server components.
 *
 * scripts/sync-release.mts writes it once, before `next build`, because a build
 * renders its pages in several worker processes: each one fetching for itself
 * could give some pages a version and others none when GitHub's rate limit runs
 * out part way through. Reading one file cannot disagree with itself.
 */

import { readFileSync } from "node:fs";
import path from "node:path";
import { parseRelease, UNKNOWN_RELEASE, type Release } from "./release";

export const RELEASE_FILE = path.join("public", "generated", "release.json");

let cached: Release | undefined;

/** The release this build names. No file, or a bad one, means naming none. */
export function buildRelease(): Release {
  cached ??= (() => {
    try {
      const { payload } = JSON.parse(readFileSync(RELEASE_FILE, "utf8")) as { payload?: unknown };
      return parseRelease(payload) ?? UNKNOWN_RELEASE;
    } catch {
      return UNKNOWN_RELEASE;
    }
  })();
  return cached;
}

/**
 * The release this build compared the checkout with, the scenes in it and the
 * decisions it was built with. Undefined when the build could not tell (no tag
 * in the checkout).
 */
export function releasedScenes():
  | { tag: string; slugs: ReadonlySet<string>; decisions: ReadonlySet<string> }
  | undefined {
  const { tag } = buildRelease();
  if (!tag) return undefined;
  try {
    const { scenes, decisions } = JSON.parse(readFileSync(RELEASE_FILE, "utf8")) as {
      scenes?: unknown;
      decisions?: unknown;
    };
    if (!Array.isArray(scenes) || !Array.isArray(decisions)) return undefined;
    const names = (from: unknown[]) => new Set(from.filter((name) => typeof name === "string"));
    return { tag, slugs: names(scenes), decisions: names(decisions) };
  } catch {
    return undefined;
  }
}
