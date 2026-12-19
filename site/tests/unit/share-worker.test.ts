import { describe, expect, it } from "vitest";
import worker from "../../worker/index";

/*
 * The Worker's share routes together (D527, D565), against an in-memory
 * bucket and a one-page site: a scene shared with a card gets a link whose
 * page names it and shows its picture, and the picture is served.
 */

const PLAY = [
  "<title>Play · Strobe</title>",
  '<meta property="og:title" content="Write a Strobe scene in your browser."/>',
  '<meta property="og:url" content="https://strobe.example/play/"/>',
  '<meta property="og:image" content="https://strobe.example/play/og-image.jpg"/>',
  '<meta name="twitter:image" content="https://strobe.example/play/og-image.jpg"/>',
].join("");

function fakeEnv() {
  const objects = new Map<string, { bytes: Uint8Array; meta: Record<string, string> }>();
  const encode = (value: string | Uint8Array) =>
    typeof value === "string" ? new TextEncoder().encode(value) : value;
  const SCENES = {
    async head(key: string) {
      const object = objects.get(key);
      return object ? { customMetadata: object.meta } : null;
    },
    async get(key: string) {
      const object = objects.get(key);
      if (!object) return null;
      return {
        text: async () => new TextDecoder().decode(object.bytes),
        arrayBuffer: async () => object.bytes.slice().buffer,
      };
    },
    async put(
      key: string,
      value: string | Uint8Array,
      options: { customMetadata?: Record<string, string>; onlyIf?: { etagDoesNotMatch: string } },
    ) {
      if (options.onlyIf?.etagDoesNotMatch === "*" && objects.has(key)) return null;
      objects.set(key, { bytes: encode(value), meta: options.customMetadata ?? {} });
    },
  };
  const ASSETS = {
    async fetch(request: Request | URL | string) {
      const url = new URL(request instanceof Request ? request.url : request.toString());
      if (url.pathname === "/play/") {
        return new Response(PLAY, { headers: { "Content-Type": "text/html; charset=utf-8" } });
      }
      return new Response("missing", { status: 404 });
    },
  };
  return { env: { SCENES, ASSETS }, objects };
}

// SOI, a 1200x630 baseline frame header, EOI: the least the Worker takes as a card.
const JPEG = [
  0xff, 0xd8, 0xff, 0xc0, 0x00, 0x11, 8, 0x02, 0x76, 0x04, 0xb0, 3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1, 0xff, 0xd9,
];
const CARD = btoa(String.fromCharCode(...JPEG));
const SCENE = { title: "rings", files: { "main.glsl": "vec4 renderMain(){}" } };

function post(body: unknown): Request {
  return new Request("https://strobe.example/api/share", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(body),
  });
}

describe("the Worker's share routes", () => {
  it("gives a scene shared with a card a page and a picture of its own", async () => {
    const { env, objects } = fakeEnv();
    const shared = await worker.fetch(post({ ...SCENE, card: CARD }), env);
    expect(shared.status).toBe(201);
    const { id, url } = (await shared.json()) as { id: string; url: string };
    expect(url).toBe(`https://strobe.example/s/${id}`);
    expect([...objects.keys()].sort()).toEqual([`cards/${id}.jpg`, `scenes/${id}.json`]);

    const page = await worker.fetch(new Request(url), env);
    const html = await page.text();
    expect(page.headers.get("Content-Type")).toContain("text/html");
    expect(html).toContain('<meta property="og:title" content="rings · a Strobe scene"/>');
    expect(html).toContain(`<meta property="og:url" content="${url}"/>`);
    expect(html, "the tab's title is the scene's").toContain("<title>rings · a Strobe scene</title>");
    expect(html).toContain(`<meta property="og:image" content="https://strobe.example/api/card/${id}.jpg"/>`);
    expect(html).toContain(`<meta name="twitter:image" content="https://strobe.example/api/card/${id}.jpg"/>`);

    const picture = await worker.fetch(new Request(`https://strobe.example/api/card/${id}.jpg`), env);
    expect(picture.status).toBe(200);
    expect(picture.headers.get("Content-Type")).toBe("image/jpeg");
    expect(picture.headers.get("X-Content-Type-Options"), "the card is not sniffed").toBe("nosniff");
    expect((await worker.fetch(post(SCENE), env)).headers.get("X-Content-Type-Options"), "nor an answer").toBe("nosniff");
    const stored = await worker.fetch(new Request(`https://strobe.example/api/scene/${id}`), env);
    expect(stored.headers.get("X-Content-Type-Options"), "nor the scene").toBe("nosniff");
    expect(new Uint8Array(await picture.arrayBuffer())).toEqual(Uint8Array.from(JPEG));
  });

  it("names a scene shared without a card the same, with or without one", async () => {
    const { env } = fakeEnv();
    const plain = (await (await worker.fetch(post(SCENE), env)).json()) as { id: string; url: string };
    const html = await (await worker.fetch(new Request(plain.url), env)).text();
    expect(html).toContain('<meta property="og:title" content="rings · a Strobe scene"/>');
    expect(html).toContain('<meta property="og:image" content="https://strobe.example/play/og-image.jpg"/>');
    expect((await worker.fetch(new Request(`https://strobe.example/api/card/${plain.id}.jpg`), env)).status).toBe(404);

    // The card is not part of the scene, so sharing it again keeps the name;
    // but a card is taken only at the first share (nobody can attach one to
    // someone else's scene afterwards).
    const again = (await (await worker.fetch(post({ ...SCENE, card: CARD }), env)).json()) as { id: string };
    expect(again.id).toBe(plain.id);
    expect((await worker.fetch(new Request(`https://strobe.example/api/card/${plain.id}.jpg`), env)).status).toBe(404);
  });

  it("keeps the first card when two writers race for it", async () => {
    const { env, objects } = fakeEnv();
    // A bucket whose head always says "no card yet", as both racers saw.
    const realHead = env.SCENES.head.bind(env.SCENES);
    env.SCENES.head = async (key: string) => (key.startsWith("cards/") ? null : realHead(key));
    const { storeCard } = await import("../../worker/share-card");
    const first = Uint8Array.from(JPEG);
    const second = Uint8Array.from([...JPEG, 0xff, 0xd9]);
    expect(await storeCard(env.SCENES, "abcdefghjk", first)).toBe(true);
    expect(await storeCard(env.SCENES, "abcdefghjk", second)).toBe(false);
    expect(objects.get("cards/abcdefghjk.jpg")?.bytes).toEqual(first);
  });

  it("counts a scene's size in bytes, with no Content-Length", async () => {
    const { env } = fakeEnv();
    // 100k three-byte characters: 100k UTF-16 units, 300k bytes.
    const big = { title: "t", files: { "main.glsl": "€".repeat(100_000) } };
    const bytes = new TextEncoder().encode(JSON.stringify(big));
    const stream = new ReadableStream<Uint8Array>({
      start(controller) {
        controller.enqueue(bytes);
        controller.close();
      },
    });
    const request = new Request("https://strobe.example/api/share", {
      method: "POST",
      body: stream,
      duplex: "half",
    } as RequestInit);
    expect(request.headers.get("Content-Length")).toBeNull();
    expect((await worker.fetch(request, env)).status).toBe(413);
  });

  it("stops reading a body that runs past the limit", async () => {
    const { readBounded } = await import("../../worker/index");
    let pulled = 0;
    const stream = new ReadableStream<Uint8Array>({
      pull(controller) {
        pulled += 1;
        controller.enqueue(new Uint8Array(1024));
      },
    });
    const request = new Request("https://strobe.example/x", {
      method: "POST",
      body: stream,
      duplex: "half",
    } as RequestInit);
    expect(await readBounded(request, 4096)).toBeUndefined();
    expect(pulled).toBeLessThan(20);
  });

  it("shares a scene whose card is not a picture, without the card", async () => {
    const { env, objects } = fakeEnv();
    const shared = await worker.fetch(post({ ...SCENE, card: "bm90IGEganBlZw==" }), env);
    expect(shared.status).toBe(201);
    expect([...objects.keys()].every((key) => key.startsWith("scenes/"))).toBe(true);
  });

  it("serves the plain page for a link to no scene", async () => {
    const { env } = fakeEnv();
    const page = await worker.fetch(new Request("https://strobe.example/s/abcdefghjk"), env);
    expect(await page.text()).toBe(PLAY);
  });
});
