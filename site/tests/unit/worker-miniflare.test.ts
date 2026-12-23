import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { build } from "esbuild";
import { Miniflare } from "miniflare";
import { fileURLToPath } from "node:url";

/*
 * The Worker's routes through a real workerd runtime (W-10, D1030): the
 * script is bundled as the deploy bundles it and run by miniflare with
 * in-memory R2 buckets and the share rate limit, so what the unit tests fake
 * (conditional puts, streamed bodies, the limiter, response headers) is
 * checked against the runtime's own behaviour.
 */

const PLAY = [
  "<title>Play · Strobe</title>",
  '<meta property="og:title" content="Write a Strobe scene in your browser."/>',
  '<meta property="og:url" content="https://strobe.example/play/"/>',
  '<meta property="og:image" content="https://strobe.example/play/og-image.jpg"/>',
  '<meta name="twitter:image" content="https://strobe.example/play/og-image.jpg"/>',
].join("");

// SOI, a 1200x630 baseline frame header, EOI: the least the Worker takes as a card.
const JPEG = [
  0xff, 0xd8, 0xff, 0xc0, 0x00, 0x11, 8, 0x02, 0x76, 0x04, 0xb0, 3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1, 0xff, 0xd9,
];
const CARD = btoa(String.fromCharCode(...JPEG));
const SCENE = { title: "rings", files: { "main.glsl": "vec4 renderMain(){}" } };
const ORIGIN = "https://strobe.example";
const CLIP = "Xenova/clip-vit-base-patch32/config.json";

let mf: Miniflare;

beforeAll(async () => {
  const bundled = await build({
    entryPoints: [fileURLToPath(new URL("../../worker/index.ts", import.meta.url))],
    bundle: true,
    write: false,
    format: "esm",
    platform: "neutral",
    target: "es2022",
  });
  const script = bundled.outputFiles[0]?.text ?? "";
  mf = new Miniflare({
    workers: [
      {
        name: "strobe",
        modules: true,
        script,
        compatibilityDate: "2026-08-01",
        r2Buckets: ["SCENES", "MODELS"],
        ratelimits: {
          SHARE_LIMIT: { namespace_id: "1001", simple: { limit: 3, period: 60 } },
          READ_LIMIT: { namespace_id: "1002", simple: { limit: 2, period: 60 } },
        },
        // The free reading's model, as a Worker of its own that answers anything.
        wrappedBindings: { AI: "ai-stub" },
        serviceBindings: {
          ASSETS: async (request: Request) =>
            new URL(request.url).pathname === "/play/"
              ? new Response(PLAY, { headers: { "Content-Type": "text/html; charset=utf-8" } })
              : new Response("missing", { status: 404 }),
        },
      },
      {
        name: "ai-stub",
        modules: true,
        script: [
          "export default function () {",
          "  return { run: async () => ({ response: '{}' }) };",
          "}",
        ].join("\n"),
      },
    ],
  });
  await mf.ready;
}, 60_000);

afterAll(async () => {
  await mf?.dispose();
});

function post(body: unknown, ip: string, headers: Record<string, string> = {}, path = "/api/share"): Promise<Response> {
  return mf.dispatchFetch(`${ORIGIN}${path}`, {
    method: "POST",
    headers: { "Content-Type": "application/json", "CF-Connecting-IP": ip, ...headers },
    body: JSON.stringify(body),
  }) as unknown as Promise<Response>;
}

type TestBucket = {
  list(): Promise<{ objects: { key: string }[] }>;
  delete(key: string): Promise<void>;
};

async function scenes(): Promise<TestBucket> {
  return (await mf.getR2Bucket("SCENES")) as unknown as TestBucket;
}

async function stored(): Promise<string[]> {
  return (await (await scenes()).list()).objects.map((object) => object.key).sort();
}

describe("the Worker's routes in workerd", () => {
  it("shares a scene with a card and serves its page, scene and picture", async () => {
    const shared = await post({ ...SCENE, card: CARD }, "198.51.100.1");
    expect(shared.status).toBe(201);
    const { id, url } = (await shared.json()) as { id: string; url: string };
    expect(url).toBe(`${ORIGIN}/s/${id}`);

    const page = await mf.dispatchFetch(url);
    const html = await page.text();
    expect(html).toContain("<title>rings · a Strobe scene</title>");
    expect(html).toContain(`<meta property="og:image" content="${ORIGIN}/api/card/${id}.jpg"/>`);

    const stored = await mf.dispatchFetch(`${ORIGIN}/api/scene/${id}`);
    expect(stored.status).toBe(200);
    expect(stored.headers.get("Cache-Control")).toContain("immutable");
    expect(stored.headers.get("X-Content-Type-Options")).toBe("nosniff");
    expect(JSON.parse(await stored.text())).toMatchObject({ title: "rings" });

    const picture = await mf.dispatchFetch(`${ORIGIN}/api/card/${id}.jpg`);
    expect(picture.headers.get("Content-Type")).toBe("image/jpeg");
    expect(new Uint8Array(await picture.arrayBuffer())).toEqual(Uint8Array.from(JPEG));
  });

  it("keeps the first card: a second share of the scene cannot replace it", async () => {
    const first = (await (await post({ ...SCENE, title: "keep" }, "198.51.100.2")).json()) as { id: string };
    const again = (await (await post({ ...SCENE, title: "keep", card: CARD }, "198.51.100.2")).json()) as {
      id: string;
    };
    expect(again.id, "the same scene has the same name").toBe(first.id);
    const picture = await mf.dispatchFetch(`${ORIGIN}/api/card/${first.id}.jpg`);
    expect(picture.status, "no card was attached after the first share").toBe(404);
  });

  it("refuses a scene that is not JSON, not a scene, or too large", async () => {
    const notJson = await mf.dispatchFetch(`${ORIGIN}/api/share`, {
      method: "POST",
      headers: { "CF-Connecting-IP": "198.51.100.3" },
      body: "{nope",
    });
    expect(notJson.status).toBe(400);
    const notScene = await post({ title: 1 }, "198.51.100.3");
    expect(notScene.status).toBe(400);
    const big = await post({ title: "t", files: { "main.glsl": "€".repeat(100_000) } }, "198.51.100.3");
    expect(big.status).toBe(413);
  });

  it("limits shares per visitor and leaves another visitor alone", async () => {
    const codes: number[] = [];
    for (let i = 0; i < 5; i += 1) {
      codes.push((await post({ ...SCENE, title: `limit ${i}` }, "198.51.100.9")).status);
    }
    expect(codes.slice(0, 3), "the first three go through").toEqual([201, 201, 201]);
    expect(codes.slice(3), "the rest wait").toEqual([429, 429]);
    expect((await post({ ...SCENE, title: "other" }, "198.51.100.10")).status).toBe(201);
  });

  it("refuses a share another site's page sends, without counting or storing it (D1198)", async () => {
    const before = await stored();
    const visitor = "198.51.100.20";
    const refused: number[] = [];
    // More than the limit of three, so a counted refusal would show below.
    for (let i = 0; i < 5; i += 1) {
      const answer = await post({ ...SCENE, title: `theirs ${i}`, card: CARD }, visitor, {
        Origin: "https://elsewhere.example",
      });
      refused.push(answer.status);
      expect(await answer.json(), "and says why").toMatchObject({ error: expect.stringContaining("another site") });
    }
    expect(refused, "every cross-site share is refused").toEqual([403, 403, 403, 403, 403]);
    const marked = await post({ ...SCENE, title: "theirs" }, visitor, { "Sec-Fetch-Site": "cross-site" });
    expect(marked.status, "one the browser marks cross-site, with no Origin").toBe(403);
    const opaque = await post({ ...SCENE, title: "theirs" }, visitor, { Origin: "null" });
    expect(opaque.status, "an opaque origin is not the site's").toBe(403);
    expect(await stored(), "nothing was stored").toEqual(before);

    const own = await post({ ...SCENE, title: "mine 1" }, visitor, { Origin: ORIGIN, "Sec-Fetch-Site": "same-origin" });
    expect(own.status, "the site's own page shares as before").toBe(201);
    const bare = await post({ ...SCENE, title: "mine 2" }, visitor);
    expect(bare.status, "a command line sends no Origin and shares as before (D527)").toBe(201);
    const third = await post({ ...SCENE, title: "mine 3" }, visitor, { Origin: ORIGIN });
    expect(third.status, "the refusals spent none of the visitor's three").toBe(201);
    expect((await post({ ...SCENE, title: "mine 4" }, visitor)).status, "which are now spent").toBe(429);
  });

  it("refuses a reading another site's page asks for, without counting it (D1198)", async () => {
    const picture = { jpegBase64: CARD };
    const visitor = "198.51.100.21";
    // As many as the limit of two, so a counted refusal would show below.
    const theirs = await post(picture, visitor, { Origin: "https://elsewhere.example" }, "/api/read-image");
    expect(theirs.status).toBe(403);
    expect(theirs.headers.get("Cache-Control"), "a refusal is not kept").toBe("no-store");
    const marked = await post(picture, visitor, { "Sec-Fetch-Site": "cross-site" }, "/api/read-image");
    expect(marked.status).toBe(403);

    const own = await post(picture, visitor, { Origin: ORIGIN }, "/api/read-image");
    expect(own.status, "the site's own page is read for").toBe(200);
    const bare = await post(picture, visitor, {}, "/api/read-image");
    expect(bare.status, "and so is a request with no Origin; the refusals spent neither").toBe(200);
    expect((await post(picture, visitor, {}, "/api/read-image")).status, "which are now spent").toBe(429);
  });

  it("stops serving a removed scene's picture, whichever object the operator deleted (D1198)", async () => {
    const shared = await post({ ...SCENE, title: "reported", card: CARD }, "198.51.100.22");
    const { id } = (await shared.json()) as { id: string };
    expect((await mf.dispatchFetch(`${ORIGIN}/api/card/${id}.jpg`)).status, "served while the scene stands").toBe(200);

    // The removal site/README.md documented first: the scene's object alone.
    await (await scenes()).delete(`scenes/${id}.json`);
    expect(await stored(), "its card is still in the bucket").toContain(`cards/${id}.jpg`);
    expect((await mf.dispatchFetch(`${ORIGIN}/api/scene/${id}`)).status).toBe(404);
    const picture = await mf.dispatchFetch(`${ORIGIN}/api/card/${id}.jpg`);
    expect(picture.status, "the picture goes with the scene").toBe(404);
    expect(picture.headers.get("Cache-Control"), "and its absence is not kept").toBe("no-store");
    const page = await mf.dispatchFetch(`${ORIGIN}/s/${id}`);
    expect(await page.text(), "the link's page names no picture of it").toBe(PLAY);
  });

  it("answers a wrong method and an unknown scene plainly", async () => {
    const get = await mf.dispatchFetch(`${ORIGIN}/api/share`);
    expect(get.status).toBe(405);
    expect(get.headers.get("Allow")).toBe("POST");
    expect((await mf.dispatchFetch(`${ORIGIN}/api/scene/abcdefghjk`)).status).toBe(404);
    const plain = await mf.dispatchFetch(`${ORIGIN}/s/abcdefghjk`);
    expect(await plain.text(), "a link to no scene serves the plain page").toBe(PLAY);
  });

  it("serves only the named model files from its bucket", async () => {
    const models = (await mf.getR2Bucket("MODELS")) as unknown as { put(key: string, value: string): Promise<unknown> };
    await models.put(CLIP, '{"ok":true}');
    await models.put("secret.txt", "private");
    const file = await mf.dispatchFetch(`${ORIGIN}/api/models/${CLIP}`);
    expect(file.status).toBe(200);
    expect(await file.text()).toBe('{"ok":true}');
    expect(file.headers.get("Content-Type")).toBe("application/json");
    const head = await mf.dispatchFetch(`${ORIGIN}/api/models/${CLIP}`, { method: "HEAD" });
    expect(head.headers.get("Content-Length")).toBe("11");
    expect((await mf.dispatchFetch(`${ORIGIN}/api/models/secret.txt`)).status, "not a window on the bucket").toBe(404);
    expect((await mf.dispatchFetch(`${ORIGIN}/api/models/${CLIP}`, { method: "POST" })).status).toBe(405);
  });
});
