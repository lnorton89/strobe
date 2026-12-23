/*
 * The website's Worker (D525, D527): the static export as assets, plus the
 * three routes that make short share links for /play.
 *
 *   POST /api/share      a scene's JSON in, `{ id, url }` out
 *   GET  /api/scene/:id  the stored scene's JSON, cached for good (it never changes)
 *   GET  /s/:id          the /play page, which loads that scene, with the
 *                        scene's own title and picture in its social tags (D565)
 *   GET  /api/card/:id.jpg  the picture Share sent with the scene (D565)
 *   POST /api/read-image a small picture in, a reading of it out, nothing kept (D560)
 *   GET  /api/models/... the in-browser CLIP's files, from R2 (D560)
 *
 * Both POSTs are refused when another site's page sends them (D1198).
 *
 * wrangler.jsonc runs this script first only for /api/* and /s/*; every
 * other request is a static file served without it.
 */

import { readBounded } from "./bounded";
import { type ModelBucket, serveModelFile } from "./model-store";
import { type Ai, readImage } from "./read-image";
import {
  type Bucket,
  MAX_BYTES,
  hasScene,
  isSceneId,
  loadScene,
  storeSceneOnce,
  validateScene,
} from "./scene-store";
import {
  CARD_BASE64_CHARS,
  type CardBucket,
  cardPage,
  hasCard,
  loadCard,
  readCard,
  storeCard,
} from "./share-card";

export { readBounded };

type Env = {
  ASSETS: { fetch(request: Request | URL | string): Promise<Response> };
  SCENES: Bucket & CardBucket;
  SHARE_LIMIT?: { limit(options: { key: string }): Promise<{ success: boolean }> };
  READ_LIMIT?: { limit(options: { key: string }): Promise<{ success: boolean }> };
  AI?: Ai;
  MODELS?: ModelBucket;
};

function json(body: unknown, status = 200, headers: Record<string, string> = {}): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json", "X-Content-Type-Options": "nosniff", ...headers },
  });
}

/**
 * Whether another site's page sent `request` (D1198). A browser names the
 * page's origin on every POST and, where it can, marks the request
 * cross-site; a page of this site names this address, whichever one it is
 * served at (the deployed one, a preview's, a desk's `wrangler dev`). A
 * command line names nothing and is let through (D527): it spends only its
 * own sender's limit, where a page would spend its visitor's.
 */
function fromAnotherSite(request: Request, url: URL): boolean {
  const origin = request.headers.get("Origin");
  if (origin !== null && origin !== url.origin) return true;
  return request.headers.get("Sec-Fetch-Site") === "cross-site";
}

function refuseAnotherSite(): Response {
  return json({ error: "another site's page cannot post here" }, 403, { "Cache-Control": "no-store" });
}

async function share(request: Request, env: Env): Promise<Response> {
  const visitor = request.headers.get("CF-Connecting-IP") ?? "unknown";
  if (env.SHARE_LIMIT && !(await env.SHARE_LIMIT.limit({ key: visitor })).success) {
    return json({ error: "too many shares; wait a minute" }, 429);
  }
  // The upload may carry a card beside the scene (D565); the scene's own
  // limit is unchanged and is measured without it.
  const most = MAX_BYTES + CARD_BASE64_CHARS + 64;
  const declared = Number(request.headers.get("Content-Length") ?? "0");
  if (declared > most) return json({ error: "the scene is too large to share" }, 413);
  const bytes = await readBounded(request, most);
  if (bytes === undefined) return json({ error: "the scene is too large to share" }, 413);
  const body = new TextDecoder().decode(bytes);
  let parsed: unknown;
  try {
    parsed = JSON.parse(body);
  } catch {
    return json({ error: "not JSON" }, 400);
  }
  const sent = (parsed as { card?: unknown } | null)?.card;
  // A card is base64, so its characters are its bytes; the rest is measured
  // in bytes, not UTF-16 units, as the limit's name says.
  const sentLength = typeof sent === "string" ? sent.length : 0;
  if (bytes.byteLength - sentLength > MAX_BYTES) {
    return json({ error: "the scene is too large to share" }, 413);
  }
  const scene = validateScene(parsed);
  if (typeof scene === "string") return json({ error: scene }, 400);
  const { id, created } = await storeSceneOnce(env.SCENES, scene);
  // A scene is public by its name and the site has no accounts, so a card is
  // taken only from the share that created the scene; re-posting an existing
  // scene cannot set or replace its card.
  const picture = created ? readCard(sent) : undefined;
  if (picture) await storeCard(env.SCENES, id, picture);
  return json({ id, url: new URL(`/s/${id}`, request.url).toString() }, 201);
}

async function card(id: string, env: Env): Promise<Response> {
  // A card is its scene's: once the scene is removed its picture is not
  // served either, whether or not the card's own object went with it (D1198).
  const bytes = (await hasScene(env.SCENES, id)) ? await loadCard(env.SCENES, id) : undefined;
  if (bytes === undefined) return json({ error: "no such card" }, 404, { "Cache-Control": "no-store" });
  return new Response(bytes, {
    headers: {
      "Content-Type": "image/jpeg",
      "X-Content-Type-Options": "nosniff",
      // A scene keeps the first card it gets, so this never changes either.
      "Cache-Control": "public, max-age=31536000, immutable",
    },
  });
}

/** The /play page for the shared scene `id`, its social tags naming that scene. */
async function sharedPage(id: string, url: URL, env: Env): Promise<Response> {
  const page = await env.ASSETS.fetch(new URL("/play/", url));
  const text = await loadScene(env.SCENES, id);
  if (!page.ok || text === undefined) return page;
  let title = "untitled";
  try {
    const stored = JSON.parse(text) as { title?: unknown };
    if (typeof stored.title === "string" && stored.title) title = stored.title;
  } catch {
    return page;
  }
  const image = (await hasCard(env.SCENES, id))
    ? new URL(`/api/card/${id}.jpg`, url).toString()
    : undefined;
  const html = cardPage(await page.text(), {
    title,
    url: new URL(`/s/${id}`, url).toString(),
    image,
  });
  const headers = new Headers(page.headers);
  headers.delete("Content-Length");
  headers.delete("ETag");
  return new Response(html, { status: page.status, headers });
}

async function scene(id: string, env: Env): Promise<Response> {
  const text = await loadScene(env.SCENES, id);
  if (text === undefined) return json({ error: "no such scene" }, 404);
  return new Response(text, {
    headers: {
      "Content-Type": "application/json",
      "X-Content-Type-Options": "nosniff",
      // A name is the content's hash, so what it names never changes.
      "Cache-Control": "public, max-age=31536000, immutable",
    },
  });
}

const worker = {
  async fetch(request: Request, env: Env): Promise<Response> {
    const url = new URL(request.url);
    const path = url.pathname;
    if (path === "/api/share") {
      if (request.method !== "POST") return json({ error: "POST a scene" }, 405, { Allow: "POST" });
      if (fromAnotherSite(request, url)) return refuseAnotherSite();
      return share(request, env);
    }
    if (path === "/api/read-image") {
      if (request.method !== "POST") return json({ error: "POST a picture" }, 405, { Allow: "POST" });
      if (fromAnotherSite(request, url)) return refuseAnotherSite();
      return readImage(request, env);
    }
    const modelFile = /^\/api\/models\/(.+)$/.exec(path);
    if (modelFile?.[1] !== undefined) return serveModelFile(modelFile[1], request.method, env.MODELS);
    const fetched = /^\/api\/scene\/([^/]+)$/.exec(path);
    if (fetched?.[1] !== undefined && request.method === "GET") return scene(fetched[1], env);
    const picture = /^\/api\/card\/([^/]+)\.jpg$/.exec(path);
    if (picture?.[1] !== undefined && request.method === "GET") return card(picture[1], env);
    const link = /^\/s\/([^/]+)\/?$/.exec(path);
    if (link?.[1] !== undefined && isSceneId(link[1])) {
      // The /play page itself; it reads the id from the address.
      return sharedPage(link[1], url, env);
    }
    return env.ASSETS.fetch(request);
  },
};

export default worker;
