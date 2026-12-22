import { describe, expect, it } from "vitest";
import { FRAME_BUDGET_MS, parseFrameTimes, readFrameTimes } from "../../src/lib/benchmarks";

/* The home page's frame times are read from README.md at build time. */

const TABLE = `
| Machine | Scene | Size | Frame |
|---|---|---|---:|
| Card A | 01-one | 1920x1080 | 0.65 ms |
| Laptop, GPU B | 11-two | 1280x720 | 70.18 ms (33.6 ms at its cheapest settings) |

| Other | table |
`;

describe("the README's frame times", () => {
  it("reads every row, and stops at the table's end", () => {
    expect(parseFrameTimes(TABLE)).toEqual([
      { machine: "Card A", slug: "01-one", size: "1920x1080", ms: 0.65 },
      { machine: "Laptop, GPU B", slug: "11-two", size: "1280x720", ms: 70.18 },
    ]);
  });

  it("fails rather than showing nothing when the table is gone or changed", () => {
    expect(() => parseFrameTimes("# Strobe\n")).toThrow(/no frame-time table/);
    expect(() => parseFrameTimes(TABLE.replace("0.65 ms", "fast"))).toThrow(/cannot read/);
  });

  it("finds the real table, with more than one machine", () => {
    const rows = readFrameTimes();
    expect(new Set(rows.map((row) => row.machine)).size).toBeGreaterThanOrEqual(3);
    expect(FRAME_BUDGET_MS).toBeCloseTo(16.67, 2);
  });
});
