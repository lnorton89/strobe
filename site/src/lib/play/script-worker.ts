/*
 * The script host for the /play page: a shim of Strobe's script API in a
 * Web Worker (D524).
 *
 * The worker runs nothing but the scene's own script, so a script cannot
 * touch the page, and a script that never returns is stopped by the page
 * terminating the worker — the browser's stand-in for the native host's
 * per-frame deadline.
 *
 * The API follows crates/strobe-script: TIME, FRAMECOUNT, every syn_* scalar
 * and every control as globals (a vector as one object whose fields are
 * overwritten each frame), _mouse/_click/_muv/_muvc, setUniform, setControl,
 * setControlNormalized, defaultControl, randomizeControl, defaultGroup,
 * randomizeGroup, the five event registrations, the deprecated `uniforms`
 * object and the legacy `inputs` view, syn_PrimeBang, syn_BassExpoCurve and
 * syn_InputLevel (D705), console/print and printGlobalKeys. textureFinalPass
 * reads the engine's 64x36 asynchronous readback of the picture, which the
 * page sends with each frame (D162, D554), nearest texel as the native host
 * does.
 */

import type {
  ConsoleLine,
  ControlInfo,
  ControlWrite,
  FromWorker,
  ToWorker,
} from "./script-protocol";

type Vector = Record<string, number>;
type Callback = string | ((...args: unknown[]) => unknown);
type Handler = {
  kind: "change" | "offToOn" | "onToOff" | "whileOn" | "whileOff";
  target: string;
  callback: Callback;
  previous?: number;
};

/**
 * The whole worker. It runs from a Blob of its own source
 * (`(${workerMain})()`), so it must not reach anything outside this
 * function: only types (erased) live at module level. Starting it this way
 * needs no bundler support for workers, which Turbopack builds lack.
 */
export function workerMain(): void {
  const scope = self as unknown as Record<string, unknown> & {
    postMessage(message: string): void;
    addEventListener(type: string, listener: (event: MessageEvent<ToWorker>) => void): void;
  };

  /*
   * The one way to the page, taken before any script text runs; the names are
   * shadowed below (W-11, D1181). A message is copied into the page whole
   * before the page can look at it, so it is measured here. It goes as text:
   * a string's length cannot be faked, where an object can hide any amount
   * behind a property the script put on a prototype. Every function used
   * after the script has run is held here, since a script can replace those
   * on the prototypes too.
   */
  const toPage = scope.postMessage.bind(scope);
  const listen = scope.addEventListener.bind(scope);
  const stringify = JSON.stringify;
  const apply = Reflect.apply;
  /** Characters of a message, and of one console line or error in it. */
  const MAX_MESSAGE = 2_000_000;
  const MAX_TEXT = 4000;

  /** Answers the page. What is too long, or no message, is sent as nothing,
   * which the page takes as the script's doing and stops it. */
  function answer(message: FromWorker) {
    let text: unknown;
    try {
      text = stringify(message);
    } catch {
      // A `toJSON` of the script's threw.
    }
    toPage(typeof text === "string" && text.length <= MAX_MESSAGE ? text : "");
  }

  function clip(text: string): string {
    return text.length > MAX_TEXT ? `${text.slice(0, MAX_TEXT)}…` : text;
  }

  /*
   * An error nobody caught (a timer's) is sent to the page by the browser with
   * its whole message, unless a listener here says it is dealt with. The next
   * frame says it happened. Nothing the script can reach is called in here: an
   * error thrown by this listener would be sent.
   */
  let strayError = false;
  const prevent = typeof Event === "undefined" ? undefined : Event.prototype.preventDefault;
  listen("error", (event) => {
    strayError = true;
    if (prevent) apply(prevent, event, []);
  });

  /*
   * A shared scene's script runs on load for whoever opens the link, so it
   * gets no way out of the worker: no network, no storage, no further
   * workers (W-08), and no message to the page but the host's answers (W-11). Each name is shadowed with `undefined` on the global and
   * on every prototype it could be reached through, before any script text
   * runs. The page's content policy says the same from outside.
   */
  (function lockDown() {
    const blocked = [
      "fetch",
      "XMLHttpRequest",
      "WebSocket",
      "WebTransport",
      "EventSource",
      "importScripts",
      "indexedDB",
      "IDBFactory",
      "caches",
      "CacheStorage",
      "BroadcastChannel",
      "Worker",
      "SharedWorker",
      "FileReaderSync",
      "RTCPeerConnection",
      "WebAssembly",
      "postMessage",
      "addEventListener",
      "onerror",
    ];
    const targets: object[] = [];
    for (let at: object | null = scope; at !== null && at !== Object.prototype; at = Object.getPrototypeOf(at)) {
      targets.push(at);
    }
    for (const target of targets) {
      for (const name of blocked) {
        try {
          Object.defineProperty(target, name, { value: undefined, writable: false, configurable: false });
        } catch {
          // Already locked on this object, which is what was wanted.
        }
      }
    }
    const nav = (scope as { navigator?: object }).navigator;
    if (nav) {
      for (const name of ["sendBeacon", "serviceWorker", "storage"]) {
        try {
          Object.defineProperty(nav, name, { value: undefined, configurable: false });
        } catch {
          // Not reachable here.
        }
      }
    }
  })();

  const KEYS: [string[], string[]] = [
    ["x", "y", "z", "w"],
    ["r", "g", "b", "a"],
  ];

  let controls: ControlInfo[] = [];
  /** The meta controls and their latest outputs (D841). */
  let metaControls: ControlInfo[] = [];
  let metaValues: Record<string, number[]> = {};
  let scalars: string[] = [];
  let consoleLines: ConsoleLine[] = [];
  let writes: ControlWrite[] = [];
  const handlers: Handler[] = [];
  /** Uniform values staged this frame, by name. */
  let staged = new Map<string, number[]>();
  /** The latest 64x36 RGB picture the page sent, for textureFinalPass. */
  let finalPass: Uint8Array | undefined;
  const FINAL_WIDTH = 64;
  const FINAL_HEIGHT = 36;

  /** The cell `t` (0..1, clamped) falls in, out of `n`: the host's `cell`. */
  function cell(t: number, n: number): number {
    if (!Number.isFinite(t)) return 0;
    return Math.min(Math.floor(Math.min(Math.max(t, 0), 1) * n), n - 1);
  }

  /** textureFinalPass(x, y): `[r, g, b]` in 0..1 at the nearest texel, y up. */
  function textureFinalPass(x: unknown, y: unknown): number[] {
    if (!finalPass || finalPass.length !== FINAL_WIDTH * FINAL_HEIGHT * 3) return [0, 0, 0];
    const at = (cell(Number(y), FINAL_HEIGHT) * FINAL_WIDTH + cell(Number(x), FINAL_WIDTH)) * 3;
    return [0, 1, 2].map((i) => (finalPass?.[at + i] ?? 0) / 255);
  }

  /** The uniforms the scene was built with, in order; sealed after load. */
  let declared: [string, number][] = [];
  let sealed = false;
  let faults = 0;
  const warned = new Set<string>();

  function say(level: ConsoleLine["level"], args: unknown[]) {
    const text = args
      .map((arg) => {
        if (typeof arg === "string") return arg;
        try {
          return JSON.stringify(arg);
        } catch {
          return String(arg);
        }
      })
      .join(" ");
    if (consoleLines.length < 200) consoleLines.push({ level, text: clip(text) });
  }

  /** An error once per distinct message, as the native host logs it. */
  function once(text: string) {
    if (warned.has(text)) return;
    warned.add(text);
    say("error", [text]);
  }

  function finite(value: unknown): number {
    const n = typeof value === "boolean" ? Number(value) : Number(value);
    return Number.isFinite(n) && Math.abs(n) <= 3.4028234663852886e38 ? n : 0;
  }

  /** Loose numbers, one array, or one {x,y,z,w} / {r,g,b,a} object. */
  function components(args: unknown[], max: number, truncate: boolean): number[] {
    let list: unknown[] = args;
    const [first] = args;
    if (args.length === 1 && first !== null && typeof first === "object") {
      if (Array.isArray(first) || ArrayBuffer.isView(first)) {
        list = Array.from(first as ArrayLike<unknown>);
      } else {
        const object = first as Vector;
        const keys = KEYS.find((names) => names[0] in object) ?? KEYS[0];
        list = keys.filter((key) => key in object).map((key) => object[key]);
      }
    }
    if (list.length === 0) throw new TypeError("expected at least one number");
    if (list.length > max && !truncate) throw new TypeError(`expected at most ${max} numbers`);
    return list.slice(0, max).map(finite);
  }

  const RESERVED = new Set(["TIME", "FRAMECOUNT", "RENDERSIZE", "PASSINDEX"]);

  function setUniform(name: unknown, ...values: unknown[]) {
    if (typeof name !== "string" || name.length === 0) {
      throw new TypeError("setUniform: the name must be a string");
    }
    if (RESERVED.has(name) || scalars.includes(name) || controls.some((c) => c.name === name)) {
      throw new TypeError(`setUniform: ${name} is a built-in uniform or a control`);
    }
    const numbers = components(values, 4, false);
    if (sealed && !declared.some(([known]) => known === name)) {
      once(`setUniform("${name}"): uniforms must be created in setup() or the first update()`);
      return;
    }
    staged.set(name, numbers);
  }

  /** The engine's name matching: case, spaces, `_` and `-` do not count. */
  function normalize(name: string): string {
    return name.replace(/[\s_-]/g, "").toLowerCase();
  }

  /** A leading `meta/` and the rest, as the native host splits it. */
  function splitMeta(name: string): [boolean, string] {
    const trimmed = name.trim();
    return trimmed.slice(0, 5).toLowerCase() === "meta/"
      ? [true, trimmed.slice(5).trim()]
      : [false, trimmed];
  }

  /** `{ bank }` from an options object: "meta", "scene" or nothing. */
  function bankOf(fn: string, options: unknown): "meta" | "scene" | undefined {
    if (options === null || typeof options !== "object" || Array.isArray(options)) return undefined;
    const bank = (options as { bank?: unknown }).bank;
    if (bank === undefined) return undefined;
    const text = String(bank).trim().toLowerCase();
    if (text === "meta" || text === "scene") return text;
    throw new TypeError(`${fn}: \`bank\` must be "scene" or "meta", not "${text}"`);
  }

  function findMeta(fn: string, name: string): ControlInfo | undefined {
    const key = normalize(name);
    const control =
      metaControls.find((c) => c.name === name) ??
      metaControls.find((c) => normalize(c.name) === key) ??
      metaControls.find((c) => (c.aliases ?? []).some((alias) => normalize(alias) === key));
    if (!control) once(`${fn}: no meta control named \`${name}\``);
    return control;
  }

  /** The control a call names, in the bank it names, and that bank. */
  function resolve(
    fn: string,
    name: unknown,
    options?: unknown,
  ): [ControlInfo, "scene" | "meta"] | undefined {
    if (typeof name !== "string") throw new TypeError(`${fn}: the name must be a string`);
    const [prefixed, rest] = splitMeta(name);
    const bank = prefixed ? "meta" : (bankOf(fn, options) ?? "scene");
    if (bank === "meta") {
      const control = findMeta(fn, rest);
      return control ? [control, "meta"] : undefined;
    }
    const control = controls.find((c) => c.name === name);
    if (!control) once(`${fn}: no control named "${name}"`);
    return control ? [control, "scene"] : undefined;
  }

  function setter(fn: string, normalized: boolean) {
    return (name: unknown, ...values: unknown[]) => {
      // An options object ({ dimension, bank }) may come last; with no
      // dimension named, every component is set.
      const last = values.at(-1);
      let options: unknown;
      let dimension: number | undefined;
      if (values.length > 1 && last !== null && typeof last === "object" && !Array.isArray(last)) {
        options = last;
        const { dimension: wanted } = last as { dimension?: unknown };
        if (wanted !== undefined) dimension = Math.floor(finite(wanted));
        values = values.slice(0, -1);
      }
      const found = resolve(fn, name, options);
      if (!found) return;
      const [control, bank] = found;
      let numbers = components(values, control.dims, true);
      if (dimension !== undefined) {
        const current = bank === "meta" ? currentMeta(control) : currentControl(control);
        numbers = current.map((value, i) => (i === dimension ? (numbers[0] ?? value) : value));
      }
      writes.push({
        op: "set",
        name: control.name,
        values: numbers,
        normalized,
        ...(bank === "meta" ? { bank } : {}),
      });
    };
  }

  function operator(fn: string, op: "default" | "randomize") {
    return (name: unknown, options?: unknown) => {
      const found = resolve(fn, name, options);
      if (!found) return;
      const [control, bank] = found;
      writes.push({ op, name: control.name, ...(bank === "meta" ? { bank } : {}) });
    };
  }

  function groupOperator(fn: string, op: "default" | "randomize") {
    return (group: unknown, options?: unknown) => {
      if (typeof group !== "string") throw new TypeError(`${fn}: the group must be a string`);
      const [prefixed, rest] = splitMeta(group);
      if (prefixed || bankOf(fn, options) === "meta") {
        const key = normalize(rest);
        const members = metaControls.filter((c) => normalize(c.group ?? "") === key);
        if (members.length === 0) once(`${fn}: no meta control group named \`${rest}\``);
        for (const control of members) writes.push({ op, name: control.name, bank: "meta" });
        return;
      }
      const members = controls.filter((c) => c.group === group);
      if (members.length === 0) once(`${fn}: no group named "${group}"`);
      for (const control of members) writes.push({ op, name: control.name });
    };
  }

  function register(kind: Handler["kind"]) {
    return (target: unknown, callback: unknown) => {
      if (typeof target !== "string") throw new TypeError("the input's name must be a string");
      if (typeof callback !== "string" && typeof callback !== "function") {
        throw new TypeError("the callback must be a function or its name");
      }
      handlers.push({ kind, target, callback: callback as Callback });
    };
  }

  /** A global's numeric value for an event: a vector's first component. */
  function inputValue(name: string): number | undefined {
    const value = scope[name];
    if (typeof value === "number") return value;
    if (value !== null && typeof value === "object") {
      const vector = value as Vector;
      return vector.x ?? vector.r;
    }
    return undefined;
  }

  function fires(kind: Handler["kind"], previous: number, current: number): boolean {
    const on = (v: number) => v >= 0.5;
    switch (kind) {
      case "change":
        return previous !== current && !(Number.isNaN(previous) && Number.isNaN(current));
      case "offToOn":
        return !on(previous) && on(current);
      case "onToOff":
        return on(previous) && !on(current);
      case "whileOn":
        return on(current);
      case "whileOff":
        return !on(current);
    }
  }

  function call(callback: Callback) {
    if (typeof callback === "function") {
      callback();
      return;
    }
    const fn = scope[callback];
    if (typeof fn === "function") (fn as () => void)();
    else once(`no function named "${callback}" to call`);
  }

  function dispatch() {
    for (const handler of handlers) {
      const current = inputValue(handler.target);
      if (current === undefined) {
        once(`nothing named "${handler.target}" to watch`);
        continue;
      }
      // A first frame has no previous value and takes the current one, so a
      // change or an edge does not fire just because the scene started.
      const previous = handler.previous ?? current;
      handler.previous = current;
      if (fires(handler.kind, previous, current)) call(handler.callback);
    }
  }

  /** The current output of a control, from its global. */
  function currentControl(control: ControlInfo): number[] {
    const value = scope[control.name];
    if (typeof value === "number") return [value];
    const vector = (value ?? {}) as Vector;
    const keys = control.dims === 3 ? ["r", "g", "b"] : KEYS[0];
    return keys.slice(0, control.dims).map((key) => vector[key] ?? 0);
  }

  /** The current output of a meta control, from the page's last frame. */
  function currentMeta(control: ControlInfo): number[] {
    const values = metaValues[control.name] ?? [];
    return Array.from({ length: control.dims }, (_, i) => values[i] ?? 0);
  }

  /** A vector global, created once and overwritten in place each frame. */
  function vector(name: string, keys: string[]): Vector {
    let object = scope[name] as Vector | undefined;
    if (object === undefined || typeof object !== "object") {
      object = Object.fromEntries(keys.map((key) => [key, 0]));
      scope[name] = object;
    }
    return object;
  }

  function writeVector(name: string, values: number[], keys: string[], aliases?: string[]) {
    const object = vector(name, [...keys, ...(aliases ?? [])]);
    values.forEach((value, i) => {
      const key = keys[i];
      if (key !== undefined) object[key] = value;
      const alias = aliases?.[i];
      if (alias !== undefined) object[alias] = value;
    });
  }

  function writeGlobals(message: Extract<ToWorker, { type: "frame" }>) {
    scope.TIME = message.time;
    scope.FRAMECOUNT = message.frame;
    finalPass = message.finalPass;
    if (message.meta) metaValues = message.meta;
    scalars.forEach((name, i) => {
      scope[name] = message.audio[i] ?? 0;
    });
    // Synesthesia's input level has no measured match; the overall level
    // stands in, as in the native host (D705).
    scope.syn_InputLevel = typeof scope.syn_Level === "number" ? scope.syn_Level : 0;
    for (const control of controls) {
      const values = message.controls[control.name] ?? [];
      if (control.dims === 1) scope[control.name] = values[0] ?? 0;
      else if (control.dims === 3) writeVector(control.name, values, ["r", "g", "b"], ["x", "y", "z"]);
      else writeVector(control.name, values, KEYS[0].slice(0, control.dims));
    }
    const m = message.mouse;
    writeVector("_mouse", m.slice(0, 4), KEYS[0]);
    writeVector("_click", m.slice(4, 7), ["x", "y", "z"]);
    writeVector("_muv", m.slice(7, 9), ["x", "y"]);
    writeVector("_muvc", m.slice(9, 11), ["x", "y"]);
  }

  /**
   * The script's own state kept in `uniforms` rather than a uniform: a
   * function, or an object with no `x`/`r` component and no `length`. The
   * native host skips these without a word (`is_script_state`).
   */
  function isScriptState(value: unknown): boolean {
    if (typeof value === "function") return true;
    if (value === null || typeof value !== "object" || Array.isArray(value)) return false;
    return !["x", "r", "length"].some((key) => key in value);
  }

  /**
   * The deprecated `uniforms` object: every other property is a setUniform.
   * A bad entry is a console error once, never a fault, as natively.
   */
  function harvestUniformsObject() {
    const object = scope.uniforms;
    if (object === null || typeof object !== "object") return;
    for (const [name, value] of Object.entries(object as Record<string, unknown>)) {
      if (isScriptState(value)) continue;
      if (typeof value !== "number" && typeof value !== "boolean" && typeof value !== "object") {
        once(`uniforms.${name}: expected a number or a vector, got a ${typeof value}`);
        continue;
      }
      try {
        setUniform(name, value);
      } catch (error) {
        once(`uniforms.${name}: ${error instanceof Error ? error.message : String(error)}`);
      }
    }
  }

  function install() {
    Object.assign(scope, {
      setUniform,
      setControl: setter("setControl", false),
      setControlNormalized: setter("setControlNormalized", true),
      defaultControl: operator("defaultControl", "default"),
      randomizeControl: operator("randomizeControl", "randomize"),
      defaultGroup: groupOperator("defaultGroup", "default"),
      randomizeGroup: groupOperator("randomizeGroup", "randomize"),
      onChange: register("change"),
      onOffToOn: register("offToOn"),
      onOnToOff: register("onToOff"),
      whileOn: register("whileOn"),
      whileOff: register("whileOff"),
      textureFinalPass,
      print: (...args: unknown[]) => say("log", args),
      printGlobalKeys: () =>
        say("log", [
          Object.keys(scope)
            .filter((key) => !key.startsWith("on") || key.length < 3)
            .sort()
            .join(" "),
        ]),
    });
    // Globals the native host defines beside the analyser's scalars:
    // Synesthesia's syn_PrimeBang (never fires, Q25), syn_BassExpoCurve and
    // syn_InputLevel (D705); the legacy `inputs` object, a read-only view of
    // the globals; and the deprecated `uniforms` object scripts assign to.
    scope.syn_PrimeBang = 0;
    scope.syn_BassExpoCurve = 0;
    scope.syn_InputLevel = 0;
    scope.inputs = new Proxy(
      {},
      {
        get: (_target, key) => scope[key as string],
        has: (_target, key) => key in scope,
        set: () => false,
      },
    );
    scope.uniforms = {};
    scope.console = {
      log: (...args: unknown[]) => say("log", args),
      info: (...args: unknown[]) => say("log", args),
      debug: (...args: unknown[]) => say("log", args),
      warn: (...args: unknown[]) => say("warn", args),
      error: (...args: unknown[]) => say("error", args),
    };
  }

  function describe(error: unknown): string {
    if (error instanceof Error) {
      const line = /<anonymous>:(\d+)/.exec(error.stack ?? "")?.[1];
      return clip(line ? `script.js:${line}: ${error.message}` : `script.js: ${error.message}`);
    }
    return clip(`script.js: ${String(error)}`);
  }

  function flatten(): number[] {
    const out: number[] = [];
    for (const [name] of declared) {
      const values = staged.get(name) ?? lastValues.get(name) ?? [];
      lastValues.set(name, values);
      out.push(values[0] ?? 0, values[1] ?? 0, values[2] ?? 0, values[3] ?? 0);
    }
    return out;
  }
  /** The last committed value of each uniform, kept through a faulted frame. */
  const lastValues = new Map<string, number[]>();

  function runFrame(message: Extract<ToWorker, { type: "frame" }>): string | undefined {
    writes = [];
    staged = new Map();
    writeGlobals(message);
    try {
      dispatch();
      const update = scope.update;
      if (typeof update === "function") (update as (dt: number) => void)(message.dt);
      harvestUniformsObject();
      faults = 0;
      return undefined;
    } catch (error) {
      faults += 1;
      staged = new Map();
      writes = [];
      return describe(error);
    }
  }

  // A listener the script cannot reach, deaf to an event it dispatches itself:
  // the page gets one answer for each message it sent, and no more.
  listen("message", (event) => {
    if (!event.isTrusted) return;
    const message = event.data;
    consoleLines = [];
    if (message.type === "load") {
      controls = message.controls;
      metaControls = message.meta ?? [];
      scalars = message.scalars;
      install();
      let error: string | undefined;
      try {
        // Indirect eval: the script's top-level declarations become globals,
        // as they are in the native host.
        (0, eval)(message.source);
        const setup = scope.setup;
        if (typeof setup === "function") (setup as () => void)();
      } catch (caught) {
        error = describe(caught);
      }
      if (error === undefined) {
        error = runFrame({
          type: "frame",
          dt: 0,
          time: 0,
          frame: 0,
          audio: [],
          controls: {},
          mouse: [],
        });
      }
      declared = [...staged].map(([name, values]) => [name, values.length]);
      for (const [name, values] of staged) lastValues.set(name, values);
      sealed = true;
      // A fault in the load's own update is reported with "loaded"; the
      // three-in-a-row count starts with the first real frame.
      faults = 0;
      answer({ type: "loaded", uniforms: declared, console: consoleLines, error });
      return;
    }
    // Three faulted frames in a row disable the script until it is reloaded.
    if (faults >= 3) {
      answer({ type: "frame", uniforms: flatten(), writes: [], console: [] });
      return;
    }
    const error = runFrame(message);
    if (faults >= 3) say("error", ["the script failed three frames in a row and is disabled"]);
    if (strayError) {
      strayError = false;
      once("script.js: an error outside setup() and update(), in a timer");
    }
    answer({
      type: "frame",
      uniforms: flatten(),
      writes,
      console: consoleLines,
      error,
    });
  });
}
