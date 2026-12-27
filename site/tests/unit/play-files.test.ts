import { constants, deflateRawSync, inflateRawSync } from "node:zlib";
import { describe, expect, it } from "vitest";
import {
  SHARE_IMAGE_BYTES,
  type Scene,
  base64ToBytes,
  bytesToBase64,
  LOCAL_BUDGET,
  MAX_SCENE_BYTES,
  decodeShare,
  encodeShare,
  fileOrder,
  forSharing,
  imageBytes,
  imageNameFor,
  parseScene,
  presetFile,
  presetName,
  MAX_ZIP_BYTES,
  addressAfterEdit,
  makeLatest,
  MAX_ZIP_ENTRIES,
  readZip,
  startupPreset,
  validFileName,
  validImageName,
  validPresetName,
  writeZip,
} from "../../src/lib/play/files";

/*
 * A sandbox scene as files (D524), with the pictures and presets the app's
 * scene folders hold (D554): what a name may be, what a link and the
 * browser's storage carry, and that a zip keeps everything.
 */

/** `n` bytes of a repeating pattern, base64. */
const picture = (n: number) => bytesToBase64(Uint8Array.from({ length: n }, (_, i) => i % 251));

const SCENE: Scene = {
  title: "with pictures",
  files: {
    "main.glsl": "#include \"helpers.glsl\"\nvec4 renderMain() { return texture(mark, _uv); }\n",
    "helpers.glsl": "float k() { return 1.0; }\n",
    "scene.json": '{ "IMAGES": [ { "NAME": "mark", "PATH": "mark.png" } ] }',
    "presets/slow one.json": '{ "name": "slow one", "scene": {} }\n',
  },
  images: { "mark.png": picture(300), "big.jpg": picture(SHARE_IMAGE_BYTES) },
};

describe("scene file names", () => {
  it("allows text files, presets under presets/, and pictures by their own rule", () => {
    expect(validFileName("main.glsl")).toBe(true);
    expect(validFileName("presets/slow one.json")).toBe(true);
    expect(validFileName("presets/../x.json")).toBe(false);
    expect(validFileName("presets/.hidden.json")).toBe(false);
    expect(validFileName("lib/noise.glsl")).toBe(false);
    expect(validFileName("mark.png")).toBe(false);
    expect(validImageName("mark.png")).toBe(true);
    expect(validImageName("photo.JPEG")).toBe(true);
    expect(validImageName("../mark.png")).toBe(false);
    expect(validImageName("clip.gif")).toBe(false);
  });

  it("keeps the app's preset-name rule", () => {
    expect(validPresetName("slow one")).toBe(true);
    expect(validPresetName("Ölçü-2_b.c")).toBe(true);
    expect(validPresetName("")).toBe(false);
    expect(validPresetName(" padded")).toBe(false);
    expect(validPresetName(".dot")).toBe(false);
    expect(validPresetName("a/b")).toBe(false);
    expect(validPresetName("x".repeat(49))).toBe(false);
    expect(presetName(presetFile("slow one"))).toBe("slow one");
    expect(presetName("scene.json")).toBeUndefined();
  });

  it("names a picked picture after itself, made valid", () => {
    expect(imageNameFor("C:\\fakepath\\my photo.png")).toBe("my-photo.png");
    expect(imageNameFor(".hidden.jpg")).toBe("hidden.jpg");
    expect(imageNameFor("notes.txt")).toBeUndefined();
  });

  it("lists presets after the scene's own files", () => {
    expect(fileOrder(SCENE.files)).toEqual([
      "main.glsl",
      "scene.json",
      "helpers.glsl",
      "presets/slow one.json",
    ]);
  });
});

describe("pictures", () => {
  it("round-trip through base64 to the bytes the engine is given", () => {
    const bytes = Uint8Array.from({ length: 70_000 }, (_, i) => (i * 7) % 256);
    expect(base64ToBytes(bytesToBase64(bytes))).toEqual(bytes);
    expect(imageBytes(SCENE)["mark.png"]).toEqual(base64ToBytes(picture(300)));
  });

  it("go in a link only while small, smallest first, and say which were left out", () => {
    const { scene, dropped } = forSharing(SCENE);
    expect(Object.keys(scene.images ?? {})).toEqual(["mark.png"]);
    expect(dropped).toEqual(["big.jpg"]);
    expect(scene.files).toEqual(SCENE.files);
    const none = forSharing({ title: "t", files: { "main.glsl": "" } });
    expect(none.scene.images).toBeUndefined();
    expect(none.dropped).toEqual([]);
  });

  it("survive a share link, and a damaged one is dropped rather than trusted", async () => {
    const { scene } = forSharing(SCENE);
    expect(await decodeShare(`#${await encodeShare(scene)}`)).toEqual(scene);
    const parsed = parseScene({
      title: "x",
      files: { "main.glsl": "vec4 renderMain() { return vec4(1.0); }" },
      images: { "ok.png": "AAAA", "bad.png": "not base64!", "../up.png": "AAAA", "x.gif": "AAAA" },
    });
    expect(parsed?.images).toEqual({ "ok.png": "AAAA" });
  });
});

/**
 * `length` zero bytes as one raw deflate stream, without deflating them all:
 * one mebibyte is deflated and ended on a byte boundary with the stream left
 * open (a sync flush), that piece is repeated, and an empty final block
 * closes it. Inflating it is the whole cost the reader under test pays;
 * building the bomb is no longer most of the test's time, which once ran
 * past vitest's five seconds on a busy machine.
 */
function zerosDeflated(length: number): Uint8Array {
  const PIECE = 1024 * 1024;
  const open = { finishFlush: constants.Z_SYNC_FLUSH };
  const whole = deflateRawSync(new Uint8Array(PIECE), open);
  const rest = deflateRawSync(new Uint8Array(length % PIECE), open);
  const close = deflateRawSync(new Uint8Array(0));
  const count = Math.floor(length / PIECE);
  const out = new Uint8Array(count * whole.length + rest.length + close.length);
  for (let i = 0; i < count; i += 1) out.set(whole, i * whole.length);
  out.set(rest, count * whole.length);
  out.set(close, count * whole.length + rest.length);
  return out;
}

describe("the .synScene zip", () => {
  it("keeps every file, preset and picture, whatever their size", async () => {
    const zip = writeZip(SCENE);
    const back = await readZip(await zip.arrayBuffer());
    expect(back.title).toBe("with-pictures");
    expect(back.files).toEqual(SCENE.files);
    expect(back.images).toEqual(SCENE.images);
  });

  it("reads a zip with no pictures as before", async () => {
    const plain = { title: "plain", files: { "main.glsl": "vec4 renderMain() { return vec4(1.0); }" } };
    const back = await readZip(await writeZip(plain).arrayBuffer());
    expect(back).toEqual(plain);
  });

  /**
   * A one-entry zip (deflated) whose directory is built by hand. `packed` is
   * the entry already deflated, for one too large to deflate here.
   */
  async function zipOf(names: string[], data: Uint8Array | { length: number; packed: Uint8Array }): Promise<ArrayBuffer> {
    const packed =
      data instanceof Uint8Array
        ? new Uint8Array(
            await new Response(new Blob([data as BlobPart]).stream().pipeThrough(new CompressionStream("deflate-raw"))).arrayBuffer(),
          )
        : data.packed;
    const local: Uint8Array[] = [];
    const central: Uint8Array[] = [];
    let offset = 0;
    for (const name of names) {
      const nameBytes = new TextEncoder().encode(name);
      const head = new DataView(new ArrayBuffer(30));
      head.setUint32(0, 0x04034b50, true);
      head.setUint16(8, 8, true);
      head.setUint32(18, packed.length, true);
      head.setUint32(22, data.length, true);
      head.setUint16(26, nameBytes.length, true);
      const entry = new Uint8Array(30 + nameBytes.length + packed.length);
      entry.set(new Uint8Array(head.buffer), 0);
      entry.set(nameBytes, 30);
      entry.set(packed, 30 + nameBytes.length);
      const dir = new DataView(new ArrayBuffer(46));
      dir.setUint32(0, 0x02014b50, true);
      dir.setUint16(10, 8, true);
      dir.setUint32(20, packed.length, true);
      dir.setUint32(24, data.length, true);
      dir.setUint16(28, nameBytes.length, true);
      dir.setUint32(42, offset, true);
      const cen = new Uint8Array(46 + nameBytes.length);
      cen.set(new Uint8Array(dir.buffer), 0);
      cen.set(nameBytes, 46);
      local.push(entry);
      central.push(cen);
      offset += entry.length;
    }
    const centralSize = central.reduce((n, c) => n + c.length, 0);
    const end = new DataView(new ArrayBuffer(22));
    end.setUint32(0, 0x06054b50, true);
    end.setUint16(8, names.length, true);
    end.setUint16(10, names.length, true);
    end.setUint32(12, centralSize, true);
    end.setUint32(16, offset, true);
    const parts = [...local, ...central, new Uint8Array(end.buffer)];
    const out = new Uint8Array(parts.reduce((n, c) => n + c.length, 0));
    let at = 0;
    for (const part of parts) {
      out.set(part, at);
      at += part.length;
    }
    return out.buffer;
  }

  it("refuses a zip that unpacks to far more than its size (a deflate bomb)", async () => {
    // 40 MiB of zeros deflates to about 40 KiB, under the compressed-size skip.
    const length = MAX_ZIP_BYTES + 8 * 1024 * 1024;
    const packed = zerosDeflated(length);
    expect(packed.length, "small enough to be read at all").toBeLessThan(64 * 1024);
    await expect(readZip(await zipOf(["main.glsl"], { length, packed }))).rejects.toThrow(/too much data/);
    // The reader inflates all of MAX_ZIP_BYTES before it can refuse, through
    // some two thousand stream reads: a second alone, several on a machine
    // busy with other work, so this test has its own allowance.
  }, 30_000);

  it("builds its bomb as a stream that inflates to the length it says", () => {
    const length = 2 * 1024 * 1024 + 4321;
    const back = inflateRawSync(zerosDeflated(length));
    expect(back.length, "every byte is there").toBe(length);
    expect(back.every((byte) => byte === 0), "and is zero").toBe(true);
  });

  it("refuses a zip that lists too many entries", async () => {
    const names = Array.from({ length: MAX_ZIP_ENTRIES + 1 }, (_, i) => `f${i}.glsl`);
    await expect(readZip(await zipOf(names, new Uint8Array(4)))).rejects.toThrow(/entries/);
  });

  it("still opens a zip of ordinary size built by hand", async () => {
    const ok = await zipOf(["main.glsl"], new TextEncoder().encode("vec4 renderMain() { return vec4(1.0); }"));
    const back = await readZip(ok);
    expect(Object.keys(back.files)).toEqual(["main.glsl"]);
  });
});

describe("the address after an edit", () => {
  it("leaves a shared scene's address, so a reload reads the autosave", () => {
    expect(addressAfterEdit("/s/abcdefghjk", "")).toBe("/play/");
    expect(addressAfterEdit("/play/", "#s=abc")).toBe("/play/");
    expect(addressAfterEdit("/play/", "")).toBeUndefined();
  });

  it("leaves a library scene's address too, and no other query", () => {
    expect(addressAfterEdit("/play/", "", "?scene=02-plasma-pulse")).toBe("/play/");
    expect(addressAfterEdit("/play/", "", "?code=abc")).toBeUndefined();
  });
});

describe("overtaken work", () => {
  it("counts only the newest job as current", () => {
    const latest = makeLatest();
    const slow = latest.begin();
    const newer = latest.begin();
    expect(latest.isCurrent(slow)).toBe(false);
    expect(latest.isCurrent(newer)).toBe(true);
  });
});

describe("a share link is bounded like an upload (W-05)", () => {
  const MAIN = "vec4 renderMain() { return vec4(1.0); }";

  /** A fragment carrying `length` zero bytes deflated: far smaller than they are. */
  function fragmentOf(length: number): string {
    const packed = zerosDeflated(length);
    let text = "";
    for (const byte of packed) text += String.fromCharCode(byte);
    return `#s=${btoa(text).replaceAll("+", "-").replaceAll("/", "_").replace(/=+$/, "")}`;
  }

  it("refuses a fragment of 100 MB of zeros, and quickly", async () => {
    const bomb = fragmentOf(100 * 1024 * 1024);
    expect(bomb.length, "the link itself is small").toBeLessThan(200_000);
    const started = performance.now();
    await expect(decodeShare(bomb), "the bomb is refused").rejects.toThrow(/too much data/);
    expect(performance.now() - started, "without inflating it all").toBeLessThan(2000);
  });

  it("still opens a scene within the budget", async () => {
    const scene: Scene = { title: "ok", files: { "main.glsl": MAIN } };
    expect(await decodeShare(`#${await encodeShare(scene)}`)).toEqual(scene);
  });

  it("refuses a scene with too many files, too much text or too many pictures", () => {
    const many = Object.fromEntries(
      Array.from({ length: 17 }, (_, i) => [`f${i}.glsl`, "x"]),
    );
    expect(parseScene({ files: { ...many, "main.glsl": MAIN } }), "17 files").toBeUndefined();
    expect(parseScene({ files: { "main.glsl": MAIN.padEnd(MAX_SCENE_BYTES + 1, " ") } }), "over 256 KB").toBeUndefined();
    const wide = "\u20ac".repeat(MAX_SCENE_BYTES / 3 + 1);
    expect(parseScene({ files: { "main.glsl": wide } }), "wide characters count as bytes").toBeUndefined();
    const big = bytesToBase64(new Uint8Array(SHARE_IMAGE_BYTES + 1024));
    expect(parseScene({ files: { "main.glsl": MAIN }, images: { "a.png": big } }), "pictures over 48 KB").toBeUndefined();
    expect(parseScene({ files: { "main.glsl": MAIN } })?.files["main.glsl"], "a small one").toBe(MAIN);
  });

  it("lets the visitor's own storage hold what a zip may", () => {
    const big = bytesToBase64(new Uint8Array(SHARE_IMAGE_BYTES + 1024));
    const own = parseScene({ files: { "main.glsl": MAIN }, images: { "a.png": big } }, LOCAL_BUDGET);
    expect(own?.images?.["a.png"], "kept").toBe(big);
  });
});

describe("the preset a scene starts from", () => {
  it("is the one saved as default, else the look a library scene comes with", () => {
    expect(startupPreset({ "main.glsl": "", "presets/slow.json": "{}" })).toBeUndefined();
    const shipped = { "main.glsl": "", "presets/built-in.json": "{}" };
    expect(startupPreset(shipped)).toBe("built-in");
    expect(startupPreset({ ...shipped, "presets/default.json": "{}" })).toBe("default");
  });
});
