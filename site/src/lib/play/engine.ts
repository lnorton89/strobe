/*
 * Loading the /play page's engine: crates/strobe-web, built by
 * scripts/build-engine.mjs into public/generated/engine/ (D524).
 *
 * The module is fetched at run time rather than bundled: it is a build
 * product of the Rust workspace, not a source file of the site.
 */

/** The wasm-bindgen class, as crates/strobe-web/src/web.rs declares it. */
export interface Engine {
  renderer(): string;
  load(
    title: string,
    files: Record<string, string>,
    assets: Record<string, Uint8Array>,
    extras: string,
  ): string;
  /** How many of the loaded scene's controls a person wrote. */
  authoredControls(): number;
  /** Starts generating controls for these files; the first progress, as JSON. */
  generateStart(
    title: string,
    files: Record<string, string>,
    assets: Record<string, Uint8Array>,
  ): string;
  /** One piece of the work: progress or the proposal, as JSON. Throws what ended it. */
  generateStep(): string;
  /** Stops a generation and frees what it made. */
  generateCancel(): void;
  /** The changed files for the controls kept in a review, as a JSON object. */
  generateApply(title: string, files: Record<string, string>, choices: string): string;
  /** What the scene names that is not here, as a JSON array of lines. */
  notesJson(): string;
  readsFinalPass(): boolean;
  /** Fills `out` (64x36 RGB) with the newest readback; false before the first. */
  finalPass(out: Uint8Array): boolean;
  /** The controls as the text of presets/<name>.json; throws for a bad name. */
  capturePreset(name: string): string;
  /**
   * Applies a preset's text, meta channel included, and shows its media
   * channel's picture from `assets`; returns what could not be applied, as JSON.
   */
  applyPreset(text: string, assets: Record<string, Uint8Array>): string;
  controlsJson(): string;
  controlOutputsJson(): string;
  extrasJson(): string;
  setControl(name: string, values: Float32Array): boolean;
  /** The meta controls (D841), in controlsJson's form. */
  metaJson(): string;
  /** Every meta control's output by name, for the script worker. */
  metaOutputsJson(): string;
  setMeta(name: string, values: Float32Array): boolean;
  setMetaNormalized(name: string, values: Float32Array): boolean;
  defaultMeta(name: string): boolean;
  /** The seed each scene's song transitions are drawn with. */
  setSeed(seed: number): void;
  /** A different scene is opening: a preset's picture behind syn_Media goes. */
  forgetMedia(): void;
  /** A different scene is opening: its controls start at their own defaults. */
  forgetControls(): void;
  /** The context was lost: drops what was on it, keeps the controls (D842). */
  lose(): void;
  /** The context came back: draws on it; load the scene again after. */
  rebind(canvas: HTMLCanvasElement): void;
  setControlNormalized(name: string, values: Float32Array): boolean;
  defaultControl(name: string): boolean;
  setScriptUniforms(flat: Float32Array): void;
  setAudioSource(name: "synthetic" | "live" | "silent"): boolean;
  pushSamples(samples: Float32Array): void;
  setSampleRate(rate: number): void;
  /** Whether the live input hears a room, and not only music (D1227). */
  setMicrophone(microphone: boolean): void;
  audioScalars(): Float32Array;
  resize(width: number, height: number): void;
  restart(): void;
  frame(
    time: number,
    dt: number,
    frame: number,
    mouse: Float32Array,
    unixSeconds: number,
    width: number,
    height: number,
  ): void;
  free(): void;
}

type EngineModule = {
  default: (options?: { module_or_path?: string }) => Promise<unknown>;
  Engine: (new (canvas: HTMLCanvasElement, sampleRate: number) => Engine) & {
    scalarNames(): string;
  };
};

/** Named by its content, so its two files are always of one build (D1344). */
const BASE = `/generated/engine/${process.env.ENGINE_BUILD}/`;

let loading: Promise<EngineModule> | undefined;

/** The engine module, initialised once per page; a failure is not kept. */
export function loadEngine(): Promise<EngineModule> {
  loading ??= (async () => {
    const bindings = (await import(
      /* webpackIgnore: true */ /* turbopackIgnore: true */ `${BASE}strobe_web.js`
    )) as EngineModule;
    await bindings.default({ module_or_path: `${BASE}strobe_web_bg.wasm` });
    return bindings;
  })().catch((caught: unknown) => {
    loading = undefined;
    throw caught;
  });
  return loading;
}

/** A control as the engine describes it: its scene.json form plus VALUE. */
export type ControlJson = {
  NAME: string;
  TYPE: string;
  MIN?: number | number[];
  MAX?: number | number[];
  DEFAULT?: number | number[];
  VALUE?: number[];
  LABELS?: string[];
  VALUES?: number[];
  UI_GROUP?: string;
  DESCRIPTION?: string;
  /** A meta control's names before D578, which still reach it. */
  ALIASES?: string[];
};

/** Components a control's TYPE carries. */
export function controlDims(type: string): number {
  const base = type.split(/[\s_-]/)[0]?.toLowerCase() ?? "";
  if (base === "xy") return 2;
  if (base === "color" || base === "colour") return 3;
  return 1;
}

/**
 * Whether the browser can give a hardware WebGL2 context. A context asked for
 * with `failIfMajorPerformanceCaveat` is refused where the browser would fall
 * back to software rendering, so null here means slow frames are likely. It
 * is asked once, on a canvas of its own that is given up at once, before the
 * engine takes its context (W-10).
 */
export function hasHardwareGl(): boolean {
  const probe = document.createElement("canvas");
  const gl = probe.getContext("webgl2", { failIfMajorPerformanceCaveat: true });
  gl?.getExtension("WEBGL_lose_context")?.loseContext();
  return gl !== null;
}
