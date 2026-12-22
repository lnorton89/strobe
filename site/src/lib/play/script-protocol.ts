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

/** Lines one message may carry: what the worker's own host collects. */
const MAX_LINES = 200;
/** Characters of a console line or an error that are kept. */
const MAX_TEXT = 4000;
/** Uniforms a script may create, and control writes one frame may ask for. */
const MAX_UNIFORMS = 1024;
const MAX_WRITES = 4096;

const isObject = (value: unknown): value is Record<string, unknown> =>
  value !== null && typeof value === "object" && !Array.isArray(value);
const clip = (text: string) => (text.length > MAX_TEXT ? `${text.slice(0, MAX_TEXT)}…` : text);

/** `value` with every item read by `read`, or undefined if it is no such list. */
function list<T>(value: unknown, most: number, read: (item: unknown) => T | undefined): T[] | undefined {
  if (!Array.isArray(value) || value.length > most) return undefined;
  const out: T[] = [];
  for (const item of value as unknown[]) {
    const made = read(item);
    if (made === undefined) return undefined;
    out.push(made);
  }
  return out;
}

function readLine(value: unknown): ConsoleLine | undefined {
  if (!isObject(value) || typeof value.text !== "string") return undefined;
  const { level } = value;
  if (level !== "log" && level !== "warn" && level !== "error") return undefined;
  return { level, text: clip(value.text) };
}

const readNumber = (value: unknown) => (typeof value === "number" ? value : undefined);

function readUniform(value: unknown): [string, number] | undefined {
  if (!Array.isArray(value) || value.length !== 2) return undefined;
  const [name, dims] = value as unknown[];
  return typeof name === "string" && name.length <= 256 && typeof dims === "number" ? [name, dims] : undefined;
}

function readWrite(value: unknown): ControlWrite | undefined {
  if (!isObject(value) || typeof value.name !== "string") return undefined;
  const { op, name } = value;
  const bank = value.bank === "meta" ? ({ bank: "meta" } as const) : {};
  if (op === "default" || op === "randomize") return { op, name, ...bank };
  const values = list(value.values, 4, readNumber);
  if (op !== "set" || values === undefined) return undefined;
  return { op, name, values, normalized: value.normalized === true, ...bank };
}

/**
 * A message from the script worker, or undefined when it is not one. The
 * scene's script shares the worker with its host and can post to the page
 * itself, so nothing it sends is taken as given: the parts that are used are
 * read out one by one into a new object (D1169).
 */
export function readFromWorker(value: unknown): FromWorker | undefined {
  if (!isObject(value)) return undefined;
  const console = list(value.console, MAX_LINES, readLine);
  if (console === undefined) return undefined;
  if (value.error !== undefined && typeof value.error !== "string") return undefined;
  const error = value.error === undefined ? undefined : clip(value.error);
  if (value.type === "loaded") {
    const uniforms = list(value.uniforms, MAX_UNIFORMS, readUniform);
    return uniforms && { type: "loaded", uniforms, console, error };
  }
  if (value.type !== "frame") return undefined;
  const uniforms = list(value.uniforms, 4 * MAX_UNIFORMS, readNumber);
  const writes = list(value.writes, MAX_WRITES, readWrite);
  return uniforms && writes && { type: "frame", uniforms, writes, console, error };
}
