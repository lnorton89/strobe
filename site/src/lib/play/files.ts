/*
 * A sandbox scene as files, and the three ways it leaves the page with no
 * server behind it (D524): a share link with the files compressed into the
 * URL's fragment, a .synScene zip, and the browser's own storage.
 *
 * The fragment never reaches a server, so a link carries a scene without
 * the site storing or seeing anything. Compression and decompression are the
 * browser's own streams (deflate-raw), as is reading a zip someone else made.
 *
 * A scene's files are text, plus the pictures its IMAGES name (D554), held
 * as base64 so the scene stays one JSON value. The zip keeps every picture;
 * a share link and the browser's storage keep them only while they are
 * small (SHARE_IMAGE_BYTES in all), and say which they left out. Presets are
 * text files under presets/, as in a scene folder.
 */

export type SceneFiles = Record<string, string>;

/** Pictures by file name, each base64 of the file's bytes. */
export type SceneImages = Record<string, string>;

export type Scene = { title: string; files: SceneFiles; images?: SceneImages };

/** The largest picture a visitor may add, in bytes. */
export const MAX_IMAGE_BYTES = 4 * 1024 * 1024;

/**
 * The pictures a share link or the browser's storage carries, in bytes in
 * all: a few small textures fit, and a link stays a link.
 */
export const SHARE_IMAGE_BYTES = 48 * 1024;

/**
 * What a scene that arrives from outside may hold (W-05). A share link, a
 * stored short link and the Worker's upload all keep to the Worker's
 * budget: 256 KB of text and at most 16 files, with the pictures inside
 * SHARE_IMAGE_BYTES. The visitor's own storage and a zip they chose keep to
 * the zip's.
 */
export type SceneBudget = { files: number; textBytes: number; imageBytes: number };

export const MAX_SCENE_BYTES = 256 * 1024;
export const MAX_SCENE_FILES = 16;

/** What a share link or another visitor's scene may carry. */
export const SHARE_BUDGET: SceneBudget = {
  files: MAX_SCENE_FILES,
  textBytes: MAX_SCENE_BYTES,
  imageBytes: SHARE_IMAGE_BYTES + 2 * 16,
};

/** The folder of a scene's presets, as in the app (strobe_scene::preset). */
export const PRESET_DIR = "presets/";

/** The files a new scene starts with. */
export const BLANK: Scene = {
  title: "untitled",
  files: {
    "main.glsl": `// A Strobe scene: renderMain() returns this pixel's colour.
// _uv is 0..1 across the picture, TIME is seconds, syn_BassLevel is the bass.

vec4 renderMain() {
    vec2 p = _uvc;
    float r = length(p);
    float ring = 0.5 + 0.5 * sin(18.0 * r - TIME * 2.0 - syn_BassLevel * 4.0);
    vec3 colour = mix(tint, vec3(1.0), ring * glow);
    return vec4(colour * smoothstep(1.2, 0.2, r), 1.0);
}
`,
    "scene.json": `{
  "TITLE": "Untitled",
  "CONTROLS": [
    { "NAME": "tint", "TYPE": "color", "DEFAULT": [0.0, 0.9, 1.0] },
    { "NAME": "glow", "TYPE": "slider", "MIN": 0, "MAX": 1, "DEFAULT": 0.4 }
  ]
}
`,
  },
};

/** The order files are shown in: the shader, its JSON, the script, the rest, presets last. */
export function fileOrder(files: SceneFiles): string[] {
  const rank = (name: string) =>
    name === "main.glsl"
      ? 0
      : name === "scene.json"
        ? 1
        : name === "script.js"
          ? 2
          : name.startsWith(PRESET_DIR)
            ? 4
            : 3;
  return Object.keys(files).sort((a, b) => rank(a) - rank(b) || a.localeCompare(b));
}

/**
 * A preset name the app accepts (strobe_scene::preset::valid_name): up to 48
 * letters, digits, spaces, - _ and ., not starting with a dot or a space.
 */
export function validPresetName(name: string): boolean {
  return (
    name.length > 0 &&
    name.length <= 48 &&
    name === name.trim() &&
    !name.startsWith(".") &&
    /^[\p{L}\p{N} ._-]+$/u.test(name)
  );
}

/** The scene file a preset lives in. */
export function presetFile(name: string): string {
  return `${PRESET_DIR}${name}.json`;
}

/**
 * The preset a scene starts from: the one saved as `default`, else the
 * `built-in` look a library scene comes with, as `strobe_scene::preset::startup`.
 */
export function startupPreset(files: SceneFiles): string | undefined {
  return ["default", "built-in"].find((name) => files[presetFile(name)] !== undefined);
}

/** The preset a file name holds, if it is one. */
export function presetName(file: string): string | undefined {
  if (!file.startsWith(PRESET_DIR) || !file.endsWith(".json")) return undefined;
  const name = file.slice(PRESET_DIR.length, -".json".length);
  return validPresetName(name) ? name : undefined;
}

/** A file name a scene may hold: a plain name ending in a text type, or a preset. */
export function validFileName(name: string): boolean {
  return (
    (/^[\w.-]+\.(glsl|frag|json|js)$/i.test(name) && !name.startsWith(".")) ||
    presetName(name) !== undefined
  );
}

/** A picture's file name: a plain name ending in .png, .jpg or .jpeg. */
export function validImageName(name: string): boolean {
  return /^[\w.-]+\.(png|jpe?g)$/i.test(name) && !name.startsWith(".");
}

/** The name a picture the visitor picked is kept under: its own, made valid. */
export function imageNameFor(picked: string): string | undefined {
  const base = picked.split(/[\\/]/).pop() ?? "";
  const cleaned = base.replace(/[^\w.-]+/g, "-").replace(/^\.+/, "");
  return validImageName(cleaned) ? cleaned : undefined;
}

/** Bytes as base64, for a picture inside the scene's JSON. */
export function bytesToBase64(bytes: Uint8Array): string {
  let text = "";
  for (let i = 0; i < bytes.length; i += 0x8000) {
    text += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  }
  return btoa(text);
}

/** The bytes a base64 string holds. */
export function base64ToBytes(text: string): Uint8Array {
  return Uint8Array.from(atob(text), (c) => c.charCodeAt(0));
}

/** Decoded size of a base64 string, without decoding it. */
function base64Bytes(text: string): number {
  const padding = text.endsWith("==") ? 2 : text.endsWith("=") ? 1 : 0;
  return Math.floor((text.length * 3) / 4) - padding;
}

/**
 * `scene` as a share link or the browser's storage carries it: every text
 * file, and the pictures while they fit in SHARE_IMAGE_BYTES together,
 * smallest first. `dropped` names the pictures left out, which the zip
 * still keeps.
 */
export function forSharing(scene: Scene): { scene: Scene; dropped: string[] } {
  const images = Object.entries(scene.images ?? {}).sort(
    ([a, x], [b, y]) => base64Bytes(x) - base64Bytes(y) || a.localeCompare(b),
  );
  const kept: SceneImages = {};
  const dropped: string[] = [];
  let total = 0;
  for (const [name, data] of images) {
    const size = base64Bytes(data);
    if (total + size <= SHARE_IMAGE_BYTES) {
      kept[name] = data;
      total += size;
    } else {
      dropped.push(name);
    }
  }
  const out: Scene = { title: scene.title, files: scene.files };
  if (Object.keys(kept).length > 0) out.images = kept;
  return { scene: out, dropped: dropped.sort() };
}

/** The scene's pictures as bytes, by name, for the engine. */
export function imageBytes(scene: Scene): Record<string, Uint8Array> {
  return Object.fromEntries(
    Object.entries(scene.images ?? {}).map(([name, data]) => [name, base64ToBytes(data)]),
  );
}

async function pump(bytes: Uint8Array, stream: CompressionStream | DecompressionStream) {
  const output = new Blob([bytes as BlobPart]).stream().pipeThrough(stream);
  return new Uint8Array(await new Response(output).arrayBuffer());
}

const deflate = (bytes: Uint8Array) => pump(bytes, new CompressionStream("deflate-raw"));
/** Most entries a zip may list, and most bytes all its entries may inflate to. */
export const MAX_ZIP_ENTRIES = 256;
export const MAX_ZIP_BYTES = 32 * 1024 * 1024;

/** What the visitor's own storage and a library scene may hold: the zip's limits. */
export const LOCAL_BUDGET: SceneBudget = {
  files: MAX_ZIP_ENTRIES,
  textBytes: MAX_ZIP_BYTES,
  imageBytes: MAX_ZIP_BYTES,
};

/**
 * Inflates `bytes`, reading the output chunk by chunk and giving up with an
 * error once it passes `limit`, so a deflate bomb never grows past it.
 */
async function inflateWithin(
  bytes: Uint8Array,
  limit: number,
  what = "the zip",
): Promise<Uint8Array> {
  const stream = new Blob([bytes as BlobPart]).stream().pipeThrough(new DecompressionStream("deflate-raw"));
  const reader = stream.getReader();
  const chunks: Uint8Array[] = [];
  let total = 0;
  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    total += value.byteLength;
    if (total > limit) {
      await reader.cancel();
      throw new Error(`${what} unpacks to too much data`);
    }
    chunks.push(value);
  }
  const out = new Uint8Array(total);
  let at = 0;
  for (const chunk of chunks) {
    out.set(chunk, at);
    at += chunk.byteLength;
  }
  return out;
}

function toBase64Url(bytes: Uint8Array): string {
  let text = "";
  for (const byte of bytes) text += String.fromCharCode(byte);
  return btoa(text).replaceAll("+", "-").replaceAll("/", "_").replace(/=+$/, "");
}

function fromBase64Url(text: string): Uint8Array {
  const binary = atob(text.replaceAll("-", "+").replaceAll("_", "/"));
  return Uint8Array.from(binary, (c) => c.charCodeAt(0));
}

const FRAGMENT_KEY = "s=";

/** The fragment (without '#') that carries `scene`. */
export async function encodeShare(scene: Scene): Promise<string> {
  const json = new TextEncoder().encode(JSON.stringify(scene));
  return FRAGMENT_KEY + toBase64Url(await deflate(json));
}

/** The scene a fragment carries, or undefined if it carries none. */
export async function decodeShare(fragment: string): Promise<Scene | undefined> {
  const text = fragment.replace(/^#/, "");
  if (!text.startsWith(FRAGMENT_KEY)) return undefined;
  const encoded = text.slice(FRAGMENT_KEY.length);
  // Deflate cannot shrink below a bit a byte, and a link that long is no link.
  if (encoded.length > MAX_SCENE_BYTES) return undefined;
  // The inflated JSON is the scene's text and pictures, base64 and escapes
  // included, so it may run past the Worker's byte budget by a third or so.
  const bytes = await inflateWithin(fromBase64Url(encoded), 2 * MAX_SCENE_BYTES, "the link");
  return parseScene(JSON.parse(new TextDecoder().decode(bytes)));
}

/*
 * Short links (D527): the site's Worker stores a shared scene as one file in
 * R2 named by its content's hash and answers with `/s/<id>`. Where there is
 * no Worker (`next dev`, a plain static host) the upload fails and Share
 * falls back to the fragment link above, which needs nothing.
 */

/** The scene id a short link's path carries (`/s/<id>`), if it is one. */
export function sharedIdFromPath(pathname: string): string | undefined {
  return /^\/s\/([2-9a-km-np-z]{10,16})\/?$/.exec(pathname)?.[1];
}

/**
 * Where the address should go once the scene on screen is edited, or
 * undefined when it already names no scene. A reload reads the shared id, the
 * fragment and the library's `?scene=` before local storage, so an address
 * that kept naming the original would bring it back over the edits the page
 * autosaved.
 */
export function addressAfterEdit(pathname: string, hash: string, search = ""): string | undefined {
  const named = hash || sharedIdFromPath(pathname) || new URLSearchParams(search).has("scene");
  return named ? "/play/" : undefined;
}

/**
 * A counter for work that can be overtaken: `begin()` starts a job and
 * `isCurrent(job)` says whether a later one has not started since.
 */
export function makeLatest(): { begin(): number; isCurrent(job: number): boolean } {
  let latest = 0;
  return {
    begin: () => (latest += 1),
    isCurrent: (job) => job === latest,
  };
}

/**
 * Uploads `scene` and returns its short link. `card` is the picture the link
 * shows where it is pasted (D565), base64 JPEG; it is not part of the scene.
 * Throws when the site cannot store the scene.
 */
export async function uploadShare(scene: Scene, card?: string): Promise<string> {
  const response = await fetch("/api/share", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(card === undefined ? scene : { ...scene, card }),
  });
  const body = (await response.json().catch(() => ({}))) as { url?: unknown; error?: unknown };
  if (!response.ok || typeof body.url !== "string") {
    throw new Error(typeof body.error === "string" ? body.error : `the site answered ${response.status}`);
  }
  return body.url;
}

/** How long a scene may take to arrive before the page goes on without it. */
const SCENE_WAIT_MS = 15_000;

/** `fetch` for a scene the page is waiting for, which gives up (D1344). */
export async function fetchSceneFile(url: string): Promise<{ status: number; ok: boolean; json: unknown }> {
  const signal = AbortSignal.timeout(SCENE_WAIT_MS);
  try {
    const response = await fetch(url, { signal });
    return { status: response.status, ok: response.ok, json: response.ok ? await response.json() : undefined };
  } catch (caught) {
    if (signal.aborted) throw new Error("it took too long to arrive; reload the page to try again");
    throw caught;
  }
}

/** The scene a short link names. */
export async function fetchShared(id: string): Promise<Scene> {
  const response = await fetchSceneFile(`/api/scene/${encodeURIComponent(id)}`);
  if (!response.ok) throw new Error(response.status === 404 ? "no such shared scene" : `the site answered ${response.status}`);
  const scene = parseScene(response.json);
  if (!scene) throw new Error("the shared scene is damaged");
  return scene;
}

/**
 * A scene from untrusted JSON: only string files and base64 pictures with
 * valid names survive, and one over `budget` (the share limits unless a
 * caller says it is the visitor's own) is refused whole (W-05).
 */
export function parseScene(value: unknown, budget: SceneBudget = SHARE_BUDGET): Scene | undefined {
  if (value === null || typeof value !== "object") return undefined;
  const { title, files, images } = value as { title?: unknown; files?: unknown; images?: unknown };
  if (files === null || typeof files !== "object") return undefined;
  const clean: SceneFiles = {};
  const entries = Object.entries(files as Record<string, unknown>);
  if (entries.length > 4 * budget.files) return undefined;
  let textBytes = 0;
  for (const [name, text] of entries) {
    if (!validFileName(name) || typeof text !== "string") continue;
    // A character is at most three bytes, so the length bounds the work.
    if (text.length > budget.textBytes) return undefined;
    textBytes += new TextEncoder().encode(text).length;
    if (textBytes > budget.textBytes) return undefined;
    clean[name] = text;
  }
  if (Object.keys(clean).length > budget.files) return undefined;
  if (!clean["main.glsl"]) return undefined;
  const scene: Scene = {
    title: typeof title === "string" && title ? title.slice(0, 80) : "untitled",
    files: clean,
  };
  if (images !== null && typeof images === "object") {
    const pictures: SceneImages = {};
    let imageBytes = 0;
    for (const [name, data] of Object.entries(images as Record<string, unknown>)) {
      if (validImageName(name) && typeof data === "string" && /^[A-Za-z0-9+/]*={0,2}$/.test(data)) {
        imageBytes += base64Bytes(data);
        if (imageBytes > budget.imageBytes) return undefined;
        pictures[name] = data;
      }
    }
    if (Object.keys(pictures).length > 0) scene.images = pictures;
  }
  return scene;
}

/* ---- zip ---------------------------------------------------------------- */

const CRC_TABLE = (() => {
  const table = new Uint32Array(256);
  for (let n = 0; n < 256; n += 1) {
    let c = n;
    for (let k = 0; k < 8; k += 1) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    table[n] = c >>> 0;
  }
  return table;
})();

function crc32(bytes: Uint8Array): number {
  let crc = 0xffffffff;
  for (const byte of bytes) crc = (CRC_TABLE[(crc ^ byte) & 0xff] ?? 0) ^ (crc >>> 8);
  return (crc ^ 0xffffffff) >>> 0;
}

/**
 * A .synScene zip: one folder named for the scene holding its files and
 * pictures, stored uncompressed (text this small gains little, a PNG or JPEG
 * is compressed already, and stored entries need no compressor to write).
 */
export function writeZip(scene: Scene): Blob {
  const encoder = new TextEncoder();
  const folder = `${scene.title.replace(/[^\w.-]+/g, "-") || "untitled"}.synScene/`;
  const parts: Uint8Array[] = [];
  const central: Uint8Array[] = [];
  let offset = 0;
  const entries: [string, Uint8Array][] = [
    ...fileOrder(scene.files).map(
      (name) => [name, encoder.encode(scene.files[name] ?? "")] as [string, Uint8Array],
    ),
    ...Object.keys(scene.images ?? {})
      .sort()
      .map((name) => [name, base64ToBytes(scene.images?.[name] ?? "")] as [string, Uint8Array]),
  ];
  for (const [name, data] of entries) {
    const path = encoder.encode(folder + name);
    const crc = crc32(data);
    const local = new DataView(new ArrayBuffer(30));
    local.setUint32(0, 0x04034b50, true);
    local.setUint16(4, 20, true);
    local.setUint16(6, 0x0800, true); // UTF-8 names
    local.setUint32(14, crc, true);
    local.setUint32(18, data.length, true);
    local.setUint32(22, data.length, true);
    local.setUint16(26, path.length, true);
    const entry = new DataView(new ArrayBuffer(46));
    entry.setUint32(0, 0x02014b50, true);
    entry.setUint16(4, 20, true);
    entry.setUint16(6, 20, true);
    entry.setUint16(8, 0x0800, true);
    entry.setUint32(16, crc, true);
    entry.setUint32(20, data.length, true);
    entry.setUint32(24, data.length, true);
    entry.setUint16(28, path.length, true);
    entry.setUint32(42, offset, true);
    parts.push(new Uint8Array(local.buffer), path, data);
    central.push(new Uint8Array(entry.buffer), path);
    offset += 30 + path.length + data.length;
  }
  const size = central.reduce((sum, part) => sum + part.length, 0);
  const end = new DataView(new ArrayBuffer(22));
  end.setUint32(0, 0x06054b50, true);
  end.setUint16(8, central.length / 2, true);
  end.setUint16(10, central.length / 2, true);
  end.setUint32(12, size, true);
  end.setUint32(16, offset, true);
  return new Blob([...parts, ...central, new Uint8Array(end.buffer)] as BlobPart[], {
    type: "application/zip",
  });
}

/**
 * The scene in a zip: the folder holding main.glsl (at any depth, so a zip
 * of a folder of scenes opens its first scene), stored or deflated entries.
 */
export async function readZip(buffer: ArrayBuffer): Promise<Scene> {
  const view = new DataView(buffer);
  let end = -1;
  for (let i = buffer.byteLength - 22; i >= Math.max(0, buffer.byteLength - 65_557); i -= 1) {
    if (view.getUint32(i, true) === 0x06054b50) {
      end = i;
      break;
    }
  }
  if (end < 0) throw new Error("not a zip file");
  const count = view.getUint16(end + 10, true);
  if (count > MAX_ZIP_ENTRIES) throw new Error(`the zip lists more than ${MAX_ZIP_ENTRIES} entries`);
  let at = view.getUint32(end + 16, true);
  const decoder = new TextDecoder();
  const entries = new Map<string, Uint8Array>();
  let budget = MAX_ZIP_BYTES;
  for (let i = 0; i < count; i += 1) {
    if (view.getUint32(at, true) !== 0x02014b50) throw new Error("a damaged zip directory");
    const method = view.getUint16(at + 10, true);
    const compressed = view.getUint32(at + 20, true);
    const nameLength = view.getUint16(at + 28, true);
    const extra = view.getUint16(at + 30, true);
    const comment = view.getUint16(at + 32, true);
    const local = view.getUint32(at + 42, true);
    const name = decoder.decode(new Uint8Array(buffer, at + 46, nameLength));
    at += 46 + nameLength + extra + comment;
    if (name.endsWith("/") || compressed > MAX_IMAGE_BYTES) continue;
    const start =
      local + 30 + view.getUint16(local + 26, true) + view.getUint16(local + 28, true);
    const raw = new Uint8Array(buffer, start, compressed);
    if (method === 0) {
      budget -= raw.byteLength;
      if (budget < 0) throw new Error("the zip unpacks to too much data");
      entries.set(name, raw);
    } else if (method === 8) {
      const bytes = await inflateWithin(raw, budget);
      budget -= bytes.byteLength;
      entries.set(name, bytes);
    }
  }
  const main = [...entries.keys()]
    .filter((name) => name.split("/").pop() === "main.glsl")
    .sort((a, b) => a.length - b.length)[0];
  if (main === undefined) throw new Error("the zip has no main.glsl");
  const folder = main.slice(0, -"main.glsl".length);
  const files: SceneFiles = {};
  const images: SceneImages = {};
  for (const [name, bytes] of entries) {
    if (!name.startsWith(folder)) continue;
    const rest = name.slice(folder.length);
    if (validFileName(rest)) files[rest] = decoder.decode(bytes);
    else if (validImageName(rest)) images[rest] = bytesToBase64(bytes);
  }
  const title =
    folder
      .replace(/\/$/, "")
      .split("/")
      .pop()
      ?.replace(/\.synScene$/i, "") || "imported";
  return Object.keys(images).length > 0 ? { title, files, images } : { title, files };
}
