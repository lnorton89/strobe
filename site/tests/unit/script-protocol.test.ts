import { describe, expect, it } from "vitest";
import { readFromWorker as readText } from "../../src/lib/play/script-protocol";

/* What the page takes from the script worker, which a hostile script shares (D1169). */

/** The message as the worker sends it: JSON text (D1181). */
const readFromWorker = (message: unknown) => readText(JSON.stringify(message));

const frame = { type: "frame", uniforms: [1, 0, 0, 0], writes: [], console: [] };

describe("a message from the script worker", () => {
  it("is read when the host sent it", () => {
    const loaded = { type: "loaded", uniforms: [["pulse", 1]], console: [{ level: "warn", text: "hi" }] };
    expect(readFromWorker(loaded)).toEqual({ ...loaded, error: undefined });
    const writes = [
      { op: "set", name: "a", values: [1], normalized: true },
      { op: "default", name: "b", bank: "meta" },
    ];
    expect(readFromWorker({ ...frame, writes, error: "x" })).toEqual({ ...frame, writes, error: "x" });
  });

  it("is refused in any other shape", () => {
    for (const bad of [
      null,
      7,
      [],
      {},
      { type: "frame" },
      { ...frame, type: "other" },
      { ...frame, uniforms: "x" },
      { ...frame, uniforms: ["1"] },
      { ...frame, uniforms: new Array(5000).fill(0) },
      { ...frame, console: [{ level: "log", text: {} }] },
      { ...frame, console: [{ level: "shout", text: "a" }] },
      { ...frame, console: new Array(201).fill({ level: "log", text: "a" }) },
      { ...frame, error: {} },
      { ...frame, writes: [null] },
      { ...frame, writes: [{ op: "set", name: "a", values: [1, 2, 3, 4, 5] }] },
      { ...frame, writes: [{ op: "format", name: "a" }] },
      { type: "loaded", uniforms: [["a", "1"]], console: [] },
      { type: "loaded", uniforms: [[{}, 1]], console: [] },
    ]) {
      expect(readFromWorker(bad), JSON.stringify(bad)?.slice(0, 80)).toBeUndefined();
    }
  });

  it("is refused when it is no text, no JSON or longer than the worker sends", () => {
    const whole = JSON.stringify(frame);
    expect(readText(whole)).toBeDefined();
    for (const bad of [frame, undefined, "", "{", `${whole}${" ".repeat(2_000_000)}`]) {
      expect(readText(bad)).toBeUndefined();
    }
  });

  it("has long text cut, not refused: a script may print what it likes", () => {
    const read = readFromWorker({ ...frame, console: [{ level: "log", text: "a".repeat(100_000) }] });
    expect(read?.console[0]?.text.length).toBe(4001);
  });

  it("carries nothing but what it names", () => {
    const read = readFromWorker({ ...frame, extra: 1, console: [{ level: "log", text: "a", html: "<b>" }] });
    expect(read).toEqual({ ...frame, console: [{ level: "log", text: "a" }], error: undefined });
  });
});
