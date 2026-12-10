/*
 * The messages between the /play page and its script worker.
 *
 * A scene's script.js runs in a Web Worker rather than in Strobe's QuickJS
 * host, which is C and does not build for the browser's wasm target (D524).
 * The worker mirrors the host's frame order: write globals, dispatch events,
 * update(dt), harvest. The page applies what comes back — uniform values and
 * control writes — to the engine one frame later, which a worker's
 * asynchronous messages cannot avoid and a scene cannot see.
 */

export type ControlInfo = {
  name: string;
  /** Components: 1 for a slider, 2 for an xy pad, 3 for a colour. */
  dims: number;
  group?: string;
  /** Other names that reach it: a meta control's names before D578. */
  aliases?: string[];
};

export type ConsoleLine = { level: "log" | "warn" | "error"; text: string };

/** Which bank a write is for: a scene control, or a meta control (D841). */
export type Bank = "scene" | "meta";

export type ControlWrite =
  | { op: "set"; name: string; values: number[]; normalized: boolean; bank?: Bank }
  | { op: "default" | "randomize"; name: string; bank?: Bank };

export type ToWorker =
  | {
      type: "load";
      source: string;
      controls: ControlInfo[];
      /** The meta controls, reached by `meta/` or `bank: "meta"` (D841). */
      meta?: ControlInfo[];
      scalars: string[];
    }
  | {
      type: "frame";
      dt: number;
      time: number;
      frame: number;
      audio: number[];
      controls: Record<string, number[]>;
      /** Every meta control's output, for a write to one component. */
      meta?: Record<string, number[]>;
      /** _mouse x, y, click x, click y; _click l, r, m; _muv; _muvc. */
      mouse: number[];
      /**
       * The picture for textureFinalPass: 64x36 RGB8, rows from the bottom
       * up, two frames old (D162, D554). Sent only to a script that calls
       * it, once the engine's first read has landed; black until then.
       */
      finalPass?: Uint8Array;
    };

export type FromWorker =
  | {
      type: "loaded";
      /** The uniforms setup() and the first update() created: [name, dims]. */
      uniforms: [string, number][];
      console: ConsoleLine[];
      error?: string;
    }
  | {
      type: "frame";
      /** Four floats per uniform, in the order "loaded" listed them. */
      uniforms: number[];
      writes: ControlWrite[];
      console: ConsoleLine[];
      error?: string;
    };
