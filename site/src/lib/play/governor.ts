/*
 * The sandbox's resolution governor (W-10): a 4K canvas with a feedback
 * chain crawls on integrated graphics, and nothing else lowers the cost. When
 * frames stay over SLOW_FRAME_MS for SLOW_FOR_MS the picture is drawn with
 * half the pixels, down to MIN_SHARE of them; the canvas is the same size on
 * the page, only its pixel grid is coarser. It never raises the resolution
 * again by itself: a visitor who wants the full picture reloads, and a
 * governor that flapped would show every change as a jump.
 */

/** A frame this slow or slower counts against the picture. */
export const SLOW_FRAME_MS = 28;
/** How long frames must stay slow before the pixel count halves. */
export const SLOW_FOR_MS = 2000;
/** The fewest pixels, as a share of the full count, the governor will go to. */
export const MIN_SHARE = 0.25;
/** A gap this long was a stall (a hidden tab, a debugger), not a slow frame. */
const STALL_MS = 250;

export type Governor = {
  /** The share of the full pixel count now drawn: 1, 0.5 or 0.25. */
  readonly share: number;
  /** The factor for each side of the canvas: the share's square root. */
  readonly side: number;
  /**
   * Feeds one frame's duration, in ms, at time `now`. True when the share just
   * changed and the canvas should be sized again.
   */
  frame(ms: number, now: number): boolean;
};

export function makeGovernor(): Governor {
  let share = 1;
  let slowSince: number | null = null;
  return {
    get share() {
      return share;
    },
    get side() {
      return Math.sqrt(share);
    },
    frame(ms, now) {
      if (ms <= 0 || ms > STALL_MS) return false;
      if (ms < SLOW_FRAME_MS) {
        slowSince = null;
        return false;
      }
      slowSince ??= now;
      if (now - slowSince < SLOW_FOR_MS || share <= MIN_SHARE) return false;
      share /= 2;
      slowSince = null;
      return true;
    },
  };
}
