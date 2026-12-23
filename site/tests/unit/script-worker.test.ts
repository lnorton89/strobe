import { readFileSync } from "node:fs";
import path from "node:path";
import vm from "node:vm";
import { describe, expect, it } from "vitest";
import { workerMain } from "../../src/lib/play/script-worker";
import type { FromWorker, ToWorker } from "../../src/lib/play/script-protocol";

/*
 * The /play page's script host (D524), driven the way the page drives it.
 *
 * The page starts the worker from `(${workerMain})()`, so each test does
 * exactly that in a fresh VM context standing in for the worker's global
 * scope: a function that reached outside itself would fail here as it would
 * in the browser.
 */

type Listener = (event: { data?: ToWorker; isTrusted: boolean; preventDefault?: () => void }) => void;

function startWorker() {
  const sent: string[] = [];
  const listeners: Record<string, Listener> = {};
  const context = vm.createContext({
    postMessage: (text: string) => sent.push(text),
    addEventListener: (type: string, listener: Listener) => {
      listeners[type] = listener;
    },
  });
  context.self = context;
  vm.runInContext(`(${workerMain.toString()})();`, context);
  const post = (data: ToWorker) => {
    listeners.message?.({ data, isTrusted: true });
    const text = sent.at(-1);
    return text ? (JSON.parse(text) as FromWorker) : undefined;
  };
  return { post, sent, listeners };
}

const SCALARS = ["syn_BassLevel", "syn_Level"];

function frame(time: number, extra: Partial<Extract<ToWorker, { type: "frame" }>> = {}) {
  return {
    type: "frame" as const,
    dt: 1 / 60,
    time,
    frame: Math.round(time * 60),
    audio: [0.25, 0.5],
    controls: { glow: [0.4], tint: [1, 0, 0] },
    mouse: [],
    ...extra,
  };
}

const CONTROLS = [
  { name: "glow", dims: 1, group: "look" },
  { name: "tint", dims: 3, group: "look" },
];

describe("the script worker", () => {
  it("reads textureFinalPass from the picture the page sends, nearest texel, y up", () => {
    const { post } = startWorker();
    post({
      type: "load",
      source: `function update() {
        setUniform("at", textureFinalPass(10.5 / 64, 20.5 / 36));
        setUniform("corner", textureFinalPass(5, 5));
      }`,
      controls: CONTROLS,
      scalars: SCALARS,
    });
    const black = post(frame(1));
    if (black?.type !== "frame") throw new Error("no frame came back");
    expect(black.uniforms).toEqual([0, 0, 0, 0, 0, 0, 0, 0]);
    const pixels = new Uint8Array(64 * 36 * 3);
    pixels.set([255, 51, 0], (20 * 64 + 10) * 3);
    pixels.set([0, 0, 255], (36 * 64 - 1) * 3);
    const lit = post(frame(2, { finalPass: pixels }));
    if (lit?.type !== "frame") throw new Error("no frame came back");
    expect(lit.uniforms).toEqual([1, 0.2, 0, 0, 0, 0, 1, 0]);
    const short = post(frame(3, { finalPass: new Uint8Array(10).fill(255) }));
    if (short?.type !== "frame") throw new Error("no frame came back");
    expect(short.uniforms.slice(0, 3)).toEqual([0, 0, 0]);
  });

  it("declares the uniforms setup and the first update create, and refuses later ones", () => {
    const { post } = startWorker();
    const loaded = post({
      type: "load",
      source: `
        function setup() { setUniform("pulse", 0); }
        function update(dt) {
          setUniform("pulse", syn_BassLevel * 2);
          if (TIME === 0) setUniform("spin", 1, 2);
          if (TIME > 0) setUniform("late", 1);
        }`,
      controls: CONTROLS,
      scalars: SCALARS,
    });
    expect(loaded?.type).toBe("loaded");
    if (loaded?.type !== "loaded") return;
    expect(loaded.uniforms).toEqual([
      ["pulse", 1],
      ["spin", 2],
    ]);
    const next = post(frame(1));
    expect(next?.type).toBe("frame");
    if (next?.type !== "frame") return;
    expect(next.uniforms).toEqual([0.5, 0, 0, 0, 1, 2, 0, 0]);
    expect(next.console.map((line) => line.text).join()).toContain("late");
  });

  it("reads controls and audio as globals and queues control writes", () => {
    const { post } = startWorker();
    post({
      type: "load",
      source: `
        function update() {
          setControl("glow", tint.r * 0.5);
          setControlNormalized("tint", [0, 1, 0]);
          randomizeGroup("look");
          console.log("level", syn_Level);
        }`,
      controls: CONTROLS,
      scalars: SCALARS,
    });
    const next = post(frame(1));
    if (next?.type !== "frame") throw new Error("no frame came back");
    expect(next.writes).toEqual([
      { op: "set", name: "glow", values: [0.5], normalized: false },
      { op: "set", name: "tint", values: [0, 1, 0], normalized: true },
      { op: "randomize", name: "glow" },
      { op: "randomize", name: "tint" },
    ]);
    expect(next.console).toEqual([{ level: "log", text: "level 0.5" }]);
  });

  it("fires edge events on transitions only, and while-events every frame", () => {
    const { post } = startWorker();
    post({
      type: "load",
      source: `
        var ups = 0, held = 0;
        onOffToOn("syn_BassLevel", "up");
        whileOn("syn_BassLevel", function () { held += 1; });
        function up() { ups += 1; }
        function update() { setUniform("counts", ups, held); }`,
      controls: CONTROLS,
      scalars: SCALARS,
    });
    const levels = [0.2, 0.8, 0.9, 0.1, 0.7];
    let last: FromWorker | undefined;
    for (const [i, bass] of levels.entries()) last = post(frame(i + 1, { audio: [bass, 0] }));
    if (last?.type !== "frame") throw new Error("no frame came back");
    expect(last.uniforms.slice(0, 2)).toEqual([2, 3]);
  });

  it("reports an exception with its line and disables the script after three faults", () => {
    const { post } = startWorker();
    post({
      type: "load",
      source: "function update() {\n  undefinedThing.x = 1;\n}",
      controls: CONTROLS,
      scalars: SCALARS,
    });
    const first = post(frame(1));
    if (first?.type !== "frame") throw new Error("no frame came back");
    expect(first.error).toMatch(/^script\.js/);
    post(frame(2));
    const third = post(frame(3));
    if (third?.type !== "frame") throw new Error("no frame came back");
    expect(third.console.map((line) => line.text).join()).toContain("disabled");
    const fourth = post(frame(4));
    if (fourth?.type !== "frame") throw new Error("no frame came back");
    expect(fourth.error).toBeUndefined();
  });

  it("is self-contained, since it runs from its own source", () => {
    const source = readFileSync(
      path.join(process.cwd(), "src", "lib", "play", "script-worker.ts"),
      "utf8",
    );
    const imports = source.match(/^import (?!type ).*$/gm) ?? [];
    expect(imports).toEqual([]);
  });
  it("defines the globals the native host adds: syn_PrimeBang, syn_BassExpoCurve, syn_InputLevel, inputs, uniforms (D705)", () => {
    // Synesthesia defines syn_PrimeBang, syn_BassExpoCurve and syn_InputLevel,
    // and so does the native host; a script reading one must not throw here.
    const { post } = startWorker();
    const loaded = post({
      type: "load",
      source: `function update() {
        setUniform("prime", syn_PrimeBang);
        setUniform("expo", syn_BassExpoCurve);
        setUniform("level", inputs.syn_InputLevel);
        uniforms.legacy = inputs.syn_BassLevel;
      }`,
      controls: CONTROLS,
      scalars: SCALARS,
    });
    if (loaded?.type !== "loaded") throw new Error("no load came back");
    expect(loaded.error, "the load faulted").toBeUndefined();
    const next = post(frame(1));
    if (next?.type !== "frame") throw new Error("no frame came back");
    expect(next.error, "the frame faulted").toBeUndefined();
    // syn_InputLevel follows syn_Level (0.5 in the frame), as natively; the
    // legacy `inputs` proxy and `uniforms` object exist as they do there.
    expect(next.uniforms).toEqual([0, 0, 0, 0, 0, 0, 0, 0, 0.5, 0, 0, 0, 0.25, 0, 0, 0]);
  });
  it("skips script state in the legacy uniforms object and never faults on it, as natively", () => {
    // Real scenes keep counters and helpers in `uniforms` (thresholder); the
    // native host skips them, and a bad entry is a console error, not a fault.
    const { post } = startWorker();
    const loaded = post({
      type: "load",
      source: `function update() {
        uniforms.counter = { count: 1 };
        uniforms.helper = function () {};
        uniforms.word = "nope";
        uniforms.level = 0.75;
      }`,
      controls: CONTROLS,
      scalars: SCALARS,
    });
    if (loaded?.type !== "loaded") throw new Error("no load came back");
    expect(loaded.error, "the load faulted").toBeUndefined();
    expect(loaded.uniforms.map(([name]) => name), "only the number is a uniform").toEqual([
      "level",
    ]);
    for (let i = 1; i <= 4; i += 1) {
      const next = post(frame(i));
      if (next?.type !== "frame") throw new Error("no frame came back");
      expect(next.error, `frame ${i} faulted`).toBeUndefined();
      expect(next.uniforms).toEqual([0.75, 0, 0, 0]);
    }
  });
});

describe("meta controls in the script worker (D841)", () => {
  const META = [
    { name: "brightness", dims: 1, group: "color", aliases: [] },
    { name: "hue", dims: 1, group: "color", aliases: [] },
    { name: "vert_mirror", dims: 1, group: "mirror", aliases: ["horizontal_mirror"] },
    { name: "low_color", dims: 3, group: "limit colors", aliases: ["limit_low"] },
  ];

  it("routes meta/ names and bank: meta to the meta bank, as the native host does", () => {
    const { post } = startWorker();
    post({
      type: "load",
      source: `function update() {
        setControl("meta/brightness", 0.25);
        setControl("hue", 0.8, { bank: "meta" });
        setControlNormalized("meta/Vert Mirror", 1);
        setControl("meta/Horizontal Mirror", 1);
        setControl("meta/low_color", 0.9, { dimension: 1 });
        defaultControl("meta/brightness");
        defaultGroup("meta/color");
        setControl("glow", 0.1);
      }`,
      controls: CONTROLS,
      meta: META,
      scalars: SCALARS,
    });
    const next = post(frame(1, { meta: { low_color: [0.1, 0.2, 0.3] } }));
    if (next?.type !== "frame") throw new Error("no frame came back");
    expect(next.writes).toEqual([
      { op: "set", name: "brightness", values: [0.25], normalized: false, bank: "meta" },
      { op: "set", name: "hue", values: [0.8], normalized: false, bank: "meta" },
      { op: "set", name: "vert_mirror", values: [1], normalized: true, bank: "meta" },
      { op: "set", name: "vert_mirror", values: [1], normalized: false, bank: "meta" },
      { op: "set", name: "low_color", values: [0.1, 0.9, 0.3], normalized: false, bank: "meta" },
      { op: "default", name: "brightness", bank: "meta" },
      { op: "default", name: "brightness", bank: "meta" },
      { op: "default", name: "hue", bank: "meta" },
      { op: "set", name: "glow", values: [0.1], normalized: false },
    ]);
    expect(next.error).toBeUndefined();
  });

  it("says once that a meta name reaches nothing, and refuses a bank that is neither", () => {
    const { post } = startWorker();
    // The first update() runs with the load, so the warnings come with it.
    const loaded = post({
      type: "load",
      source: `function update() { setControl("meta/sparkle", 1); defaultGroup("meta/nope"); }`,
      controls: CONTROLS,
      meta: META,
      scalars: SCALARS,
    });
    if (loaded?.type !== "loaded") throw new Error("not loaded");
    expect(loaded.console.map((line) => line.text)).toEqual([
      "setControl: no meta control named `sparkle`",
      "defaultGroup: no meta control group named `nope`",
    ]);
    expect(loaded.error).toBeUndefined();
    const again = post(frame(1));
    if (again?.type !== "frame") throw new Error("no frame came back");
    expect(again.writes).toEqual([]);
    expect(again.console).toEqual([]);

    const bad = startWorker();
    bad.post({
      type: "load",
      source: `function update() { setControl("glow", 1, { bank: "output" }); }`,
      controls: CONTROLS,
      meta: META,
      scalars: SCALARS,
    });
    const refused = bad.post(frame(1));
    if (refused?.type !== "frame") throw new Error("no frame came back");
    expect(refused.error).toMatch(/`bank` must be "scene" or "meta", not "output"/);
  });
});

describe("the script worker's reach (W-08)", () => {
  it("has no network, storage or further workers inside a script", () => {
    const { post } = startWorker();
    const loaded = post({
      type: "load",
      source: `console.log([
        typeof fetch,
        typeof XMLHttpRequest,
        typeof WebSocket,
        typeof importScripts,
        typeof indexedDB,
        typeof Worker,
        typeof self.fetch,
        typeof globalThis.fetch,
      ].join(","));
      let reached = "no";
      try { reached = typeof Object.getPrototypeOf(self).fetch; } catch (e) { reached = "blocked"; }
      console.log(reached);
      try { fetch("/api/share"); console.log("called"); } catch (e) { console.log("threw"); }`,
      controls: CONTROLS,
      scalars: SCALARS,
    });
    if (loaded?.type !== "loaded") throw new Error("no loaded message came back");
    const lines = loaded.console.map((line) => line.text);
    expect(lines[0], "every network and storage global is undefined").toBe(
      Array(8).fill("undefined").join(","),
    );
    expect(lines[1], "the prototype chain does not give it back").not.toBe("function");
    expect(lines[2], "calling it throws instead of sending").toBe("threw");
  });

  it("still runs a script that does not reach out", () => {
    const { post } = startWorker();
    const loaded = post({
      type: "load",
      source: `function update() { setUniform("a", 1); }`,
      controls: CONTROLS,
      scalars: SCALARS,
    });
    if (loaded?.type !== "loaded") throw new Error("no loaded message came back");
    expect(loaded.error, "no error").toBeUndefined();
  });

  /* What a shared scene's script can make the page take in (W-11, D1181). */
  const load = (source: string) => ({ type: "load" as const, source, controls: CONTROLS, scalars: SCALARS });

  it("gives a script no way to send a message, and answers only the page's", () => {
    const { post, sent, listeners } = startWorker();
    const loaded = post(
      load(`
        var proto = Object.getPrototypeOf(globalThis);
        console.log([typeof postMessage, typeof self.postMessage, typeof (proto && proto.postMessage), typeof addEventListener].join());
        try { self.postMessage("x".repeat(1e7)); } catch (e) { console.log("refused"); }
        try { Object.defineProperty(self, "postMessage", { value: 1 }); } catch (e) { console.log("locked"); }
        function update() {}`),
    );
    expect(loaded?.console.map((line) => line.text)).toEqual([
      "undefined,undefined,undefined,undefined",
      "refused",
      "locked",
    ]);
    // An event the script dispatches itself is not trusted, and not answered.
    listeners.message?.({ data: frame(1), isTrusted: false });
    expect(sent).toHaveLength(1);
  });

  it("sends nothing in place of a message made too long, whatever the script changed", () => {
    const LONG = `"x".repeat(5e6)`;
    for (const trick of [
      `Object.prototype.toJSON = function () { return ${LONG}; };`,
      `Object.prototype.toJSON = function () { throw 1; };`,
      `Array.prototype.push = function (line) { this[this.length] = line; this[this.length] = ${LONG}; };`,
      `String.prototype.slice = function () { return ${LONG}; }; JSON.stringify = function () { return "{}"; };`,
    ]) {
      const { post, sent } = startWorker();
      post(load("function update() {}"));
      post(load(`${trick} console.log(${LONG}); function update() { console.log(${LONG}); }`));
      post(frame(1));
      expect(sent, trick).toHaveLength(3);
      expect(sent.slice(1), trick).toEqual(["", ""]);
    }
  });

  it("cuts a long line and a long error, and goes on", () => {
    const { post } = startWorker();
    post(load(`function update() { console.log("a".repeat(3e6)); throw new Error("b".repeat(3e6)); }`));
    const answered = post(frame(1));
    expect(answered?.console[0]?.text).toHaveLength(4001);
    expect(answered?.error).toHaveLength(4001);
  });

  it("deals with an error nobody caught, and says so with the next frame", () => {
    const { post, listeners } = startWorker();
    post(load("function update() {}"));
    listeners.error?.({ isTrusted: true });
    expect(post(frame(1))?.console[0]?.text).toMatch(/outside setup\(\) and update\(\)/);
    expect(post(frame(2))?.console).toEqual([]);
  });
});
