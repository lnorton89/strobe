import { describe, expect, it } from "vitest";
import { MIN_SHARE, SLOW_FOR_MS, makeGovernor } from "../../src/lib/play/governor";

/* The resolution governor (W-10): slow frames for two seconds halve the pixels. */

/** Feeds `ms`-long frames from `from` until `until`; the times at which it changed. */
function run(governor: ReturnType<typeof makeGovernor>, ms: number, from: number, until: number) {
  const changes: number[] = [];
  for (let now = from; now <= until; now += ms) if (governor.frame(ms, now)) changes.push(now);
  return changes;
}

describe("the governor", () => {
  it("leaves a picture that keeps up alone", () => {
    const governor = makeGovernor();
    expect(run(governor, 16.7, 0, 60_000), "no change").toEqual([]);
    expect(governor.share, "full").toBe(1);
  });

  it("halves the pixels once frames stay over 28 ms for two seconds", () => {
    const governor = makeGovernor();
    const changes = run(governor, 40, 0, 10_000);
    expect(changes[0], "after two seconds, not before").toBeGreaterThanOrEqual(SLOW_FOR_MS);
    expect(changes[0], "and soon after").toBeLessThan(SLOW_FOR_MS + 100);
    expect(governor.side ** 2, "a share, however it is measured").toBeCloseTo(governor.share, 9);
  });

  it("stops at a quarter of the pixels", () => {
    const governor = makeGovernor();
    run(governor, 40, 0, 60_000);
    expect(governor.share, "the floor").toBe(MIN_SHARE);
  });

  it("is not moved by one slow frame, a stall, or a recovery", () => {
    const governor = makeGovernor();
    expect(governor.frame(500, 100), "a hidden tab's gap").toBe(false);
    run(governor, 16, 0, 1500);
    run(governor, 40, 1500, 3000);
    run(governor, 16, 3000, 3100);
    run(governor, 40, 3100, 4500);
    expect(governor.share, "slow spells under two seconds").toBe(1);
  });
});
