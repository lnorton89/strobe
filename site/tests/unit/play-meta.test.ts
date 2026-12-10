import { describe, expect, it } from "vitest";
import { applyWrite, metaInfo } from "../../src/lib/play/meta";

/*
 * The page's half of the meta controls (D841): the worker's view of the bank,
 * and where a script's write lands.
 */

function recorder() {
  const calls: [string, string, number[]][] = [];
  const record =
    (method: string) =>
    (name: string, values?: Float32Array): boolean => {
      calls.push([method, name, values ? Array.from(values) : []]);
      return true;
    };
  return {
    calls,
    engine: {
      setControl: record("setControl"),
      setControlNormalized: record("setControlNormalized"),
      defaultControl: record("defaultControl"),
      setMeta: record("setMeta"),
      setMetaNormalized: record("setMetaNormalized"),
      defaultMeta: record("defaultMeta"),
    },
  };
}

describe("the meta controls on the page", () => {
  it("describes the bank to the worker with dims, groups and the old names", () => {
    expect(
      metaInfo([
        {
          NAME: "vert_mirror",
          TYPE: "toggle",
          UI_GROUP: "mirror",
          ALIASES: ["horizontal_mirror"],
        },
        { NAME: "low_color", TYPE: "color", UI_GROUP: "limit colors" },
      ]),
    ).toEqual([
      {
        name: "vert_mirror",
        dims: 1,
        group: "mirror",
        aliases: ["horizontal_mirror"],
      },
      { name: "low_color", dims: 3, group: "limit colors", aliases: [] },
    ]);
  });

  it("sends a meta write to the meta bank and a scene write to the scene", () => {
    const { calls, engine } = recorder();
    applyWrite(engine, {
      op: "set",
      name: "hue",
      values: [0.25],
      normalized: false,
      bank: "meta",
    });
    applyWrite(engine, {
      op: "set",
      name: "hue",
      values: [1],
      normalized: true,
      bank: "meta",
    });
    applyWrite(engine, { op: "default", name: "hue", bank: "meta" });
    applyWrite(engine, {
      op: "set",
      name: "glow",
      values: [0.5],
      normalized: false,
    });
    applyWrite(engine, {
      op: "set",
      name: "glow",
      values: [1],
      normalized: true,
      bank: "scene",
    });
    applyWrite(engine, { op: "default", name: "glow" });
    applyWrite(engine, { op: "randomize", name: "glow" });
    expect(calls).toEqual([
      ["setMeta", "hue", [0.25]],
      ["setMetaNormalized", "hue", [1]],
      ["defaultMeta", "hue", []],
      ["setControl", "glow", [0.5]],
      ["setControlNormalized", "glow", [1]],
      ["defaultControl", "glow", []],
    ]);
  });
});
