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
    modules: true,
    script,
    compatibilityDate: "2026-08-01",
    r2Buckets: ["SCENES", "MODELS"],
    ratelimits: { SHARE_LIMIT: { namespace_id: "1001", simple: { limit: 3, period: 60 } } },
    serviceBindings: {
      ASSETS: async (request: Request) =>
        new URL(request.url).pathname === "/play/"
          ? new Response(PLAY, { headers: { "Content-Type": "text/html; charset=utf-8" } })
          : new Response("missing", { status: 404 }),
        },
  });
  await mf.ready;
}, 60_000);

afterAll(async () => {
  await mf?.dispose();
});

function post(body: unknown, ip: string): Promise<Response> {
  return mf.dispatchFetch(`${ORIGIN}/api/share`, {
    method: "POST",
    headers: { "Content-Type": "application/json", "CF-Connecting-IP": ip },
    body: JSON.stringify(body),
  }) as unknown as Promise<Response>;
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
