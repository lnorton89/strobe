"use client";

/*
 * The shader sandbox (D524): Strobe's own scene player running in the page,
 * an editor beside it, the scene's controls under it.
 *
 * - Edits recompile after a pause in typing (or at once with Ctrl+Enter). A
 *   failed compile keeps the last good picture and marks the error's line.
 * - script.js runs in a Web Worker (lib/play/script-worker.ts), one frame
 *   behind the picture; a frame that does not come back within a second
 *   stops the script, as the native host's deadline does.
 * - Audio is the synthetic 120 BPM track, the microphone, another tab's sound,
 *   a file, or silence.
 * - Nothing is stored on a server: the scene autosaves in this browser,
 *   shares as a link with the files in the URL's fragment, and exports as a
 *   .synScene zip the app opens.
 * - A scene is its files, as in the app (D554): #include finds the scene's
 *   own .glsl files, IMAGES reads pictures the visitor adds (kept in the
 *   zip, and in a link or this browser while small), a script that calls
 *   textureFinalPass gets the engine's 64x36 readback, and presets are
 *   presets/<name>.json files saved and applied by the app's own rules.
 * - Generate controls runs in the frame loop, one step per animation frame
 *   between the scene's own frames (D558), so the preview keeps playing. What
 *   it proposes changes nothing until it is accepted; then it is an edit like
 *   any other, and it can be undone.
 * - From image (D560) makes scenes from a picture, loaded only when asked for.
 *   What it hands back is a text scene like any other.
 */

import Link from "next/link";
import { lazy, Suspense, useCallback, useEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import CodeEditor, { type LineError } from "@/components/play/CodeEditor";
import Disclosure from "@/components/Disclosure";
import ControlsPanel from "@/components/play/ControlsPanel";
import GeneratePanel, { type GenerateState } from "@/components/play/GeneratePanel";
import {
  type LiveAudio,
  TabAudioError,
  canShareTabAudio,
  openFile,
  openMicrophone,
  openTabAudio,
} from "@/lib/play/audio";
import { cardFromCanvas } from "@/lib/play/card";
import { makeGovernor } from "@/lib/play/governor";
import { type ControlJson, type Engine, controlDims, hasHardwareGl, loadEngine } from "@/lib/play/engine";
import { applyWrite, metaInfo } from "@/lib/play/meta";
import {
  BLANK,
  MAX_IMAGE_BYTES,
  SHARE_IMAGE_BYTES,
  type Scene,
  bytesToBase64,
  decodeShare,
  encodeShare,
  fetchSceneFile,
  fetchShared,
  fileOrder,
  forSharing,
  imageBytes,
  imageNameFor,
  LOCAL_BUDGET,
  parseScene,
  presetFile,
  startupPreset,
  presetName,
  addressAfterEdit,
  makeLatest,
  readZip,
  sharedIdFromPath,
  uploadShare,
  validFileName,
  validPresetName,
  writeZip,
} from "@/lib/play/files";
import {
  type GenerateAnswer,
  type ReviewRow,
  changedFiles,
  choicesFrom,
  failureMessage,
  nextStepAt,
  nothingToOffer,
  reviewRows,
  sameSources,
  undoGenerate,
  usesIncludes,
} from "@/lib/play/generate";
import {
  type ConsoleLine,
  type ControlInfo,
  type FromWorker,
  type ToWorker,
  readFromWorker,
} from "@/lib/play/script-protocol";

const FromImagePanel = lazy(() => import("@/components/play/FromImagePanel"));

export type LibraryScene = { slug: string; title: string };

type AudioMode = "synthetic" | "mic" | "tab" | "file" | "silent";

/** What the tab-sharing strip says above its button; a failure brings its own words. */
type TabShare = { state: "ask" | "opening" | "cancelled" | "no-audio" | "ended" } | { state: "failed"; why: string };

const TAB_HOW = "Pick the tab that is playing, tick \u201cShare tab audio\u201d, then press Share.";

function tabShareText(share: TabShare): string {
  switch (share.state) {
    case "ask":
    case "opening":
      return `${TAB_HOW} Only the sound is used, and it stays in this page.`;
    case "cancelled":
      return `Nothing was shared, so the sound source is as it was. ${TAB_HOW}`;
    case "no-audio":
      return `What you shared came without its sound. ${TAB_HOW}`;
    case "ended":
      return "Sharing stopped, so the scene hears nothing now. Share a tab again, or choose another audio source.";
    case "failed":
      return `The browser could not share a tab: ${share.why}`;
  }
}

/** Whether a tab's sound can be shared never changes while the page is open. */
const neverChanges = () => () => undefined;

const STORAGE_KEY = "strobe.play.scene";
/** Set in session storage while a scene is compiling: still set on load means the last compile never came back (W-07). */
const COMPILING_KEY = "strobe.play.compiling";
/** Context losses this close together stop the scene running by itself (W-07). */
const LOSS_WINDOW_MS = 10_000;
/** After this long without the engine the page says the download is slow. */
const SLOW_START_MS = 15_000;
const RECOMPILE_MS = 450;
const SCRIPT_DEADLINE_MS = 1000;
/** What a script that posts to the page itself is told (D1169). */
const NOT_ITS_HOST =
  "script.js: it sent the page a message only Strobe's script host may send; the script is stopped until the next compile";
const MAX_CONSOLE = 200;
/** The textureFinalPass picture: 64x36 RGB, as the engine reads it back. */
const FINAL_PASS_BYTES = 64 * 36 * 3;
/** How often the progress line may redraw the page while a generation runs. */
const PROGRESS_MS = 100;

/** `main.glsl:12:5: message` and `main.glsl:12: message`, as the player and the worker write them. */
function lineErrors(error: string): Map<string, LineError[]> {
  const out = new Map<string, LineError[]>();
  for (const line of error.split("\n")) {
    // The player may put `pass N: ` before the location.
    const match = /([\w.-]+\.(?:glsl|frag|js|json)):(\d+)(?::(\d+))?:\s*(.*)$/.exec(line.trim());
    if (!match) continue;
    const [, file = "", row = "0", column, message = ""] = match;
    const list = out.get(file) ?? [];
    list.push({ line: Number(row), column: column ? Number(column) : undefined, message });
    out.set(file, list);
  }
  return out;
}

/** The controls scene.json declares, read leniently for the script worker. */
function declaredControls(json: string | undefined): ControlInfo[] {
  try {
    const parsed = JSON.parse(json ?? "{}") as { CONTROLS?: unknown };
    if (!Array.isArray(parsed.CONTROLS)) return [];
    return parsed.CONTROLS.flatMap((raw: unknown) => {
      const control = raw as { NAME?: unknown; TYPE?: unknown; UI_GROUP?: unknown };
      if (typeof control.NAME !== "string") return [];
      return [
        {
          name: control.NAME,
          dims: controlDims(typeof control.TYPE === "string" ? control.TYPE : "slider"),
          group: typeof control.UI_GROUP === "string" ? control.UI_GROUP : undefined,
        },
      ];
    });
  } catch {
    return [];
  }
}

/**
 * A fresh script worker, started from the file scripts/build-script-worker.mts
 * writes from `workerMain`. A file has the policy of its own response, which
 * allows the `eval` a scene's script needs and no network (public/_headers); a
 * Blob worker would inherit the page's policy and could do neither (W-08).
 */
function startScriptWorker(): Worker {
  return new Worker("/generated/script-worker.js");
}

function readStored(): Scene | undefined {
  try {
    const text = window.localStorage.getItem(STORAGE_KEY);
    return text ? parseScene(JSON.parse(text), LOCAL_BUDGET) : undefined;
  } catch {
    return undefined;
  }
}

function setCompiling(on: boolean) {
  try {
    if (on) window.sessionStorage.setItem(COMPILING_KEY, "1");
    else window.sessionStorage.removeItem(COMPILING_KEY);
  } catch {
    // Session storage blocked: the guard is lost, nothing else.
  }
}

function compileWasUnfinished(): boolean {
  try {
    return window.sessionStorage.getItem(COMPILING_KEY) !== null;
  } catch {
    return false;
  }
}

function store(scene: Scene) {
  try {
    window.localStorage.setItem(STORAGE_KEY, JSON.stringify(scene));
  } catch {
    try {
      // Too big with its pictures: keep the text and the small ones.
      window.localStorage.setItem(STORAGE_KEY, JSON.stringify(forSharing(scene).scene));
    } catch {
      // Storage full or blocked: the share link and the zip still work.
    }
  }
}

/** Makes the address stop naming a scene, so a reload brings the autosaved one. */
function leaveNamedAddress() {
  const { pathname, hash, search } = window.location;
  const away = addressAfterEdit(pathname, hash, search);
  if (away !== undefined) history.replaceState(null, "", away);
}

const BUTTON =
  "inline-flex items-center gap-1.5 border border-hairline-strong px-2.5 py-1.5 font-mono text-[11px] uppercase tracking-[0.1em] text-bright transition-colors hover:border-accent hover:text-accent-text disabled:opacity-40";
const SELECT =
  "border border-hairline-strong bg-ground px-2 py-1.5 font-mono text-[11px] uppercase tracking-[0.08em] text-bright";

export default function PlayApp({ library }: { library: LibraryScene[] }) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const engine = useRef<Engine | null>(null);
  const scalarNames = useRef<string[]>([]);
  const [renderer, setRenderer] = useState("");
  const [fatal, setFatal] = useState<string | null>(null);
  /** The engine is taking long to arrive (D1344). */
  const [slowStart, setSlowStart] = useState(false);
  /** The engine threw while drawing a frame, which a wasm trap leaves unusable (W-07). */
  const [stopped, setStopped] = useState<string | null>(null);
  /** A scene that is not run by itself, and why; Run it or Open blank answers (W-07). */
  const [held, setHeld] = useState<{ scene: Scene; why: "crash" | "context" } | null>(null);
  const lossTimes = useRef<number[]>([]);
  /** Halves the picture's pixels while frames stay slow (W-10); `fit` sizes the canvas again. */
  const governor = useRef(makeGovernor());
  const fit = useRef<() => void>(() => undefined);
  const stoppedRef = useRef(false);
  /** The browser has taken the WebGL context and not yet given it back (D559). */
  const [lostContext, setLostContext] = useState(false);
  const contextLost = useRef(false);

  const [scene, setScene] = useState<Scene | null>(null);
  const [active, setActive] = useState("main.glsl");
  const [error, setError] = useState<string | null>(null);
  const [scriptError, setScriptError] = useState<string | null>(null);
  const [controls, setControls] = useState<ControlJson[]>([]);
  const [metaControls, setMetaControls] = useState<ControlJson[]>([]);
  const [consoleLines, setConsoleLines] = useState<ConsoleLine[]>([]);
  const [playing, setPlaying] = useState(true);
  const [autoCompile, setAutoCompile] = useState(true);
  const [audioMode, setAudioMode] = useState<AudioMode>("synthetic");
  /** Sharing a tab's sound: how to, then what came of it (D1280). */
  const [tabShare, setTabShare] = useState<TabShare | null>(null);
  /** Unknown (null) in the built HTML, before the browser has been asked. */
  const tabAudio = useSyncExternalStore<boolean | null>(neverChanges, canShareTabAudio, () => null);
  /** Somebody came by a shared link: the page says what they are looking at. */
  const [visitor, setVisitor] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  /** What the scene names that is not here: a picture, cube face or MEDIA picture not added. */
  const [notes, setNotes] = useState<string[]>([]);
  /** What Share made, shown in a box under the toolbar until dismissed. */
  const [shared, setShared] = useState<{
    url: string;
    copied: boolean;
    working: boolean;
    problem?: string;
    /** Pictures too large for a link, which the zip still keeps. */
    dropped?: string[];
  } | null>(null);
  const [fps, setFps] = useState(0);
  /** A compile has succeeded, so the status line may say so. */
  const [compiledOnce, setCompiledOnce] = useState(false);
  /** How many of the scene's controls a person wrote, for the button's wording. */
  const [authored, setAuthored] = useState(0);
  /** Generate controls' strip: progress, its review, or what came of it. */
  const [generate, setGenerate] = useState<GenerateState | null>(null);
  /** The run in progress: the scene it measures and when its next step may go. */
  const generating = useRef<{
    snapshot: Scene;
    started: number;
    nextAt: number;
    shownAt: number;
  } | null>(null);
  /** From image: mounted once first asked for, and open or closed after that. */
  const [fromImage, setFromImage] = useState<"unmounted" | "open" | "closed">("unmounted");
  /** A scene compile() was already called for, which the edit timer skips. */
  const compiledAlready = useRef<Scene | null>(null);

  const live = useRef<LiveAudio | null>(null);
  /** Which audio choice is newest: a microphone opened for an older one is closed. */
  const audioChoices = useRef(makeLatest());
  const worker = useRef<Worker | null>(null);
  /** Which compile is newest: a slow one finding it has been overtaken stops. */
  const compiles = useRef(makeLatest());
  const awaiting = useRef<number | null>(null);
  /** What the script's load said was wrong; each frame's own answer would otherwise wipe it (W-07). */
  const loadError = useRef<string | null>(null);
  const controlsDirty = useRef(false);
  /** The script reads the picture, so each frame message carries it. */
  const readsFinal = useRef(false);
  const finalPass = useRef(new Uint8Array(FINAL_PASS_BYTES));
  const clock = useRef({ time: 0, frame: 0, last: 0 });
  const playingRef = useRef(playing);
  playingRef.current = playing;
  const mouse = useRef({ x: 0, y: 0, cx: 0, cy: 0, held: [0, 0, 0], inside: false });
  const sceneRef = useRef<Scene | null>(null);
  sceneRef.current = scene;
  const audioRef = useRef(audioMode);
  audioRef.current = audioMode;
  /** The scene an address brought, until it is edited or another is opened (W-06). */
  const fromAddress = useRef<Scene | null>(null);
  /** The last scene that compiled, which a rebuilt engine plays first (D559). */
  const goodScene = useRef<Scene | null>(null);

  const log = useCallback((lines: ConsoleLine[]) => {
    if (lines.length === 0) return;
    setConsoleLines((old) => [...old, ...lines].slice(-MAX_CONSOLE));
  }, []);

  /* ---- the engine ------------------------------------------------------ */

  useEffect(() => {
    let cancelled = false;
    // Not a deadline: on a slow line the download is only slow.
    const slow = window.setTimeout(() => setSlowStart(true), SLOW_START_MS);
    (async () => {
      try {
        const bindings = await loadEngine().finally(() => window.clearTimeout(slow));
        setSlowStart(false);
        if (cancelled || !canvas.current) return;
        if (!hasHardwareGl()) {
          setNotice(
            "This browser is drawing with software, not a graphics chip, so frames will be slow. The picture lowers its resolution to keep up.",
          );
        }
        const made = new bindings.Engine(canvas.current, 48_000);
        engine.current = made;
        // Each visit draws its own sequence of looks, as the app seeds from
        // the clock.
        made.setSeed(Date.now());
        scalarNames.current = JSON.parse(bindings.Engine.scalarNames()) as string[];
        setRenderer(made.renderer());
        setMetaControls(JSON.parse(made.metaJson()) as ControlJson[]);
      } catch (caught) {
        setFatal(String(caught));
        return;
      }
      const sharedId = sharedIdFromPath(window.location.pathname);
      let first = sharedId
        ? await fetchShared(sharedId).catch((caught: unknown) => {
            setNotice(`Shared scene: ${String(caught)}`);
            return undefined;
          })
        : undefined;
      first ??= await decodeShare(window.location.hash).catch(() => undefined);
      const slug = new URLSearchParams(window.location.search).get("scene");
      if (!first && slug) {
        first = await fetchScene(slug).catch((caught: unknown) => {
          setNotice(`Scene: ${String(caught)}`);
          return undefined;
        });
      }
      // A scene that came from an address is not the visitor's own: it is
      // not stored until they edit it, so a friend's link never replaces
      // their autosaved work (W-06).
      if (first) fromAddress.current = first;
      if (first && !slug) setVisitor(true);
      first ??= readStored() ?? BLANK;
      if (cancelled) return;
      if (compileWasUnfinished() && first !== BLANK) {
        // The last compile never came back: the scene may be what killed the
        // tab or the GPU. Start blank, keep the scene stored, and ask (W-07).
        setCompiling(false);
        setHeld({ scene: first, why: "crash" });
        fromAddress.current = BLANK;
        first = BLANK;
      }
      setScene(first);
      // Back from a provider's sign-in, which leaves a code in the address:
      // the panel finishes it, and opens itself.
      if (new URLSearchParams(window.location.search).has("code")) setFromImage("closed");
    })();
    return () => {
      cancelled = true;
      window.clearTimeout(slow);
      engine.current?.free();
      engine.current = null;
    };
  }, []);

  /* ---- compiling -------------------------------------------------------- */

  const stopScript = useCallback(() => {
    worker.current?.terminate();
    worker.current = null;
    awaiting.current = null;
  }, []);

  const compile = useCallback(
    async (next: Scene, fresh = false) => {
      const made = engine.current;
      // With the context gone nothing can compile; the rebuild compiles the
      // scene as it then is.
      if (!made || contextLost.current || stoppedRef.current) return;
      stopScript();
      const mine = compiles.current.begin();
      setScriptError(null);
      loadError.current = null;
      readsFinal.current = false;
      let extras: [string, number][] = [];
      let script: Worker | null = null;
      const source = next.files["script.js"];
      if (source !== undefined) {
        script = startScriptWorker();
        const loaded = await new Promise<Extract<FromWorker, { type: "loaded" }> | "bad" | null>(
          (resolve) => {
            const timer = window.setTimeout(() => resolve(null), SCRIPT_DEADLINE_MS * 2);
            script?.addEventListener(
              "message",
              (event: MessageEvent<unknown>) => {
                window.clearTimeout(timer);
                const data = readFromWorker(event.data);
                resolve(data?.type === "loaded" ? data : "bad");
              },
              { once: true },
            );
            const message: ToWorker = {
              type: "load",
              source,
              controls: declaredControls(next.files["scene.json"]),
              meta: metaInfo(JSON.parse(made.metaJson()) as ControlJson[]),
              scalars: scalarNames.current,
            };
            script?.postMessage(message);
          },
        );
        if (loaded === null || loaded === "bad") {
          script.terminate();
          script = null;
          loadError.current =
            loaded === "bad" ? NOT_ITS_HOST : "script.js: setup() did not return; the script is stopped";
          setScriptError(loadError.current);
        } else {
          log(loaded.console);
          extras = loaded.uniforms;
          if (loaded.error) {
            loadError.current = loaded.error;
            setScriptError(loaded.error);
          }
        }
      }
      // The script takes a while to load; the context can go meanwhile, or a
      // newer compile can start, which owns the scene now. This one's worker
      // was never kept, so nothing else will stop it.
      if (contextLost.current || engine.current !== made || !compiles.current.isCurrent(mine)) {
        script?.terminate();
        return;
      }
      try {
        setCompiling(true);
        let json = made.load(next.title, next.files, imageBytes(next), JSON.stringify(extras));
        goodScene.current = next;
        // A newly opened scene starts from its startup preset, as in the app.
        const startup = startupPreset(next.files);
        const look = startup === undefined ? undefined : next.files[presetFile(startup)];
        if (fresh && look !== undefined) {
          try {
            const problems = JSON.parse(made.applyPreset(look, imageBytes(next))) as string[];
            if (problems.length > 0) setNotice(`Preset ${startup}: ${problems.join("; ")}`);
            json = made.controlsJson();
          } catch (caught) {
            setNotice(`Preset ${startup}: ${String(caught)}`);
          }
        }
        setControls(JSON.parse(json) as ControlJson[]);
        setMetaControls(JSON.parse(made.metaJson()) as ControlJson[]);
        setNotes(JSON.parse(made.notesJson()) as string[]);
        setAuthored(made.authoredControls());
        setCompiledOnce(true);
        readsFinal.current = made.readsFinalPass();
        setError(null);
        if (script) {
          const host = script;
          host.onmessage = (event: MessageEvent<unknown>) => {
            if (worker.current !== host || !engine.current) return;
            // One answer to each frame asked for, in the host's shape. The
            // script shares the worker with it: anything else, or anything
            // more, is the script's doing, and a flood of answers would keep
            // the deadline from ever passing (D1169).
            const data = awaiting.current === null ? undefined : readFromWorker(event.data);
            if (data?.type !== "frame") {
              stopScript();
              setScriptError(NOT_ITS_HOST);
              return;
            }
            awaiting.current = null;
            engine.current.setScriptUniforms(new Float32Array(data.uniforms));
            for (const write of data.writes) applyWrite(engine.current, write);
            // The panel catches up with script writes at most ten times a
            // second, from the frame loop: a script that writes every frame
            // would otherwise re-render the page every frame.
            if (data.writes.length > 0) controlsDirty.current = true;
            log(data.console);
            setScriptError(data.error ?? loadError.current);
          };
          worker.current = script;
        }
      } catch (caught) {
        script?.terminate();
        setError(String(caught));
      } finally {
        setCompiling(false);
      }
    },
    [log, stopScript],
  );

  // Compile a newly opened scene at once, an edit after a pause.
  const opened = useRef<Scene | null>(null);
  /** The scene this effect last saw, so only a changed one is an edit. */
  const seen = useRef<Scene | null>(null);
  useEffect(() => {
    if (!scene) return;
    if (fromAddress.current !== scene) {
      fromAddress.current = null;
      store(scene);
      // Every way of changing the scene ends here (typing, a file, a picture,
      // a preset, generated controls, the name), and none of them may be
      // lost to an address that still names the original.
      if (seen.current !== null && seen.current !== scene) leaveNamedAddress();
    }
    seen.current = scene;
    // An edit stops a run: what it measured is no longer the scene.
    const run = generating.current;
    if (run && !sameSources(scene, run.snapshot)) {
      generating.current = null;
      engine.current?.generateCancel();
      setGenerate({
        state: "message",
        tone: "info",
        text: "You edited the scene, so measuring stopped. Nothing else changed. Generate again when you are ready.",
      });
    }
    if (compiledAlready.current === scene) return;
    const fresh = opened.current === null || opened.current.title !== scene.title;
    if (fresh || !autoCompile) {
      if (fresh) {
        opened.current = scene;
        void compile(scene, true);
      }
      return;
    }
    const timer = window.setTimeout(() => void compile(scene), RECOMPILE_MS);
    return () => window.clearTimeout(timer);
  }, [scene, autoCompile, compile]);

  /* ---- generating controls ---------------------------------------------- */

  /** One step of a run, if one is running and its turn has come. */
  const stepGenerate = useCallback((now: number) => {
    const run = generating.current;
    const made = engine.current;
    if (!run || !made || now < run.nextAt) return;
    const started = performance.now();
    let answer: GenerateAnswer;
    try {
      answer = JSON.parse(made.generateStep()) as GenerateAnswer;
    } catch (caught) {
      generating.current = null;
      setGenerate({ state: "message", tone: "error", text: failureMessage(caught, run.snapshot) });
      return;
    }
    const cost = performance.now() - started;
    run.nextAt = nextStepAt(started, cost);
    // The script's deadline does not count the time this took from it.
    if (awaiting.current !== null) awaiting.current += cost;
    if (answer.state === "running") {
      if (now - run.shownAt >= PROGRESS_MS) {
        run.shownAt = now;
        setGenerate({ state: "running", progress: answer });
      }
      return;
    }
    generating.current = null;
    const seconds = (performance.now() - run.started) / 1000;
    setGenerate(
      answer.kept.length === 0
        ? { state: "message", tone: "info", text: nothingToOffer(answer) }
        : {
            state: "review",
            proposal: answer,
            rows: reviewRows(answer),
            snapshot: run.snapshot,
            seconds,
          },
    );
  }, []);

  /* ---- the frame loop --------------------------------------------------- */

  useEffect(() => {
    let raf = 0;
    let frames = 0;
    let since = performance.now();
    let panelAt = 0;
    const step = (now: number) => {
      const made = engine.current;
      const element = canvas.current;
      if (!made || !element || contextLost.current) return;
      const c = clock.current;
      const gap = c.last === 0 ? 0 : now - c.last;
      const dt = c.last === 0 ? 1 / 60 : Math.min((now - c.last) / 1000, 0.1);
      c.last = now;
      if (!playingRef.current) {
        // Paused, the picture holds and the measuring goes on behind it.
        stepGenerate(now);
        return;
      }
      c.time += dt;
      c.frame += 1;
      if (governor.current.frame(gap, now)) {
        fit.current();
        setNotice(
          "Frames were slow, so the picture is drawn with fewer pixels. Reload the page to try the full size again.",
        );
      }

      if (live.current) made.pushSamples(live.current.drain());
      const m = mouse.current;
      const sign = m.held.some((h) => h > 0) ? 1 : -1;
      const w = element.width;
      const h = element.height;
      const mouseValues = [
        m.x,
        m.y,
        m.cx * sign,
        m.cy * sign,
        ...m.held,
        m.x / w,
        m.y / h,
        (m.x - 0.5 * w) / h,
        (m.y - 0.5 * h) / h,
      ];
      made.frame(c.time, dt, c.frame, new Float32Array(mouseValues), Date.now() / 1000, w, h);
      stepGenerate(now);

      const script = worker.current;
      if (script) {
        if (awaiting.current === null) {
          awaiting.current = now;
          const message: ToWorker = {
            type: "frame",
            dt,
            time: c.time,
            frame: c.frame,
            audio: Array.from(made.audioScalars()),
            controls: JSON.parse(made.controlOutputsJson()) as Record<string, number[]>,
            meta: JSON.parse(made.metaOutputsJson()) as Record<string, number[]>,
            mouse: mouseValues,
          };
          // The readback lags the picture by two frames, as in the app
          // (D162); until its first read lands the script sees black.
          if (readsFinal.current && made.finalPass(finalPass.current)) {
            message.finalPass = finalPass.current.slice();
          }
          script.postMessage(message);
        } else if (now - awaiting.current > SCRIPT_DEADLINE_MS) {
          script.terminate();
          worker.current = null;
          awaiting.current = null;
          setScriptError(
            `script.js: a frame ran past ${SCRIPT_DEADLINE_MS} ms; the script is stopped until the next compile`,
          );
        }
      }

      if (controlsDirty.current && now - panelAt >= 100) {
        controlsDirty.current = false;
        panelAt = now;
        setControls(JSON.parse(made.controlsJson()) as ControlJson[]);
        setMetaControls(JSON.parse(made.metaJson()) as ControlJson[]);
      }

      frames += 1;
      if (now - since >= 1000) {
        setFps(Math.round((frames * 1000) / (now - since)));
        frames = 0;
        since = now;
      }
    };
    const tick = (now: number) => {
      raf = requestAnimationFrame(tick);
      try {
        step(now);
      } catch (caught) {
        // After a wasm trap every frame would throw again and the picture
        // would freeze with only the console to say so: stop and say it.
        cancelAnimationFrame(raf);
        stoppedRef.current = true;
        stopScript();
        setStopped(String(caught));
      }
    };
    raf = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(raf);
  }, [stepGenerate, stopScript]);

  // The canvas's pixels follow its box, at up to twice the CSS size.
  useEffect(() => {
    const element = canvas.current;
    if (!element) return;
    const size = () => {
      const ratio = Math.min(window.devicePixelRatio || 1, 2) * governor.current.side;
      const width = Math.max(1, Math.round(element.clientWidth * ratio));
      const height = Math.max(1, Math.round(element.clientHeight * ratio));
      if (element.width === width && element.height === height) return;
      element.width = width;
      element.height = height;
      // A rebuilt engine takes the canvas's size when the context comes back.
      if (contextLost.current) return;
      try {
        engine.current?.resize(width, height);
      } catch (caught) {
        setError(String(caught));
      }
    };
    fit.current = size;
    const observer = new ResizeObserver(size);
    observer.observe(element);
    return () => observer.disconnect();
  }, []);

  /* ---- audio ------------------------------------------------------------ */

  const chooseAudio = useCallback(async (mode: Exclude<AudioMode, "tab">, file?: File) => {
    const made = engine.current;
    if (!made) return;
    const mine = audioChoices.current.begin();
    setTabShare(null);
    live.current?.stop();
    live.current = null;
    try {
      if (mode === "mic" || mode === "file") {
        const opened = mode === "mic" ? await openMicrophone() : file ? await openFile(file) : null;
        if (!opened) return;
        // The permission prompt can stay up while another source is chosen;
        // what it then opens is nobody's, and only this can close it.
        if (!audioChoices.current.isCurrent(mine)) {
          opened.stop();
          return;
        }
        live.current = opened;
        made.setSampleRate(opened.sampleRate);
        made.setMicrophone(mode === "mic");
        made.setAudioSource("live");
      } else {
        made.setAudioSource(mode);
      }
      setAudioMode(mode);
    } catch (caught) {
      if (!audioChoices.current.isCurrent(mine)) return;
      made.setAudioSource("synthetic");
      setAudioMode("synthetic");
      setNotice(`Audio: ${String(caught)}`);
    }
  }, []);

  /**
   * Another tab's sound. What was playing goes on until the tab is shared, so
   * closing the picker changes nothing.
   */
  const shareTab = useCallback(async () => {
    const made = engine.current;
    if (!made) return;
    const mine = audioChoices.current.begin();
    setTabShare({ state: "opening" });
    try {
      const opened = await openTabAudio(() => {
        if (live.current !== opened) return;
        live.current = null;
        engine.current?.setAudioSource("silent");
        setAudioMode("silent");
        setTabShare({ state: "ended" });
      });
      if (!audioChoices.current.isCurrent(mine)) {
        opened.stop();
        return;
      }
      live.current?.stop();
      live.current = opened;
      made.setSampleRate(opened.sampleRate);
      // A tab has no room in it, however quiet it plays (D1227).
      made.setMicrophone(false);
      made.setAudioSource("live");
      setAudioMode("tab");
      setTabShare(null);
    } catch (caught) {
      if (!audioChoices.current.isCurrent(mine)) return;
      if (!live.current && audioRef.current !== "silent") {
        // A microphone or file still opening was given up for this.
        made.setAudioSource("synthetic");
        setAudioMode("synthetic");
      }
      setTabShare(
        caught instanceof TabAudioError ? { state: caught.reason } : { state: "failed", why: String(caught) },
      );
    }
  }, []);

  useEffect(() => {
    const choices = audioChoices.current;
    return () => {
      choices.begin();
      live.current?.stop();
    };
  }, []);

  /* ---- scene actions ---------------------------------------------------- */

  async function fetchScene(slug: string): Promise<Scene> {
    const response = await fetchSceneFile(`/generated/play/${encodeURIComponent(slug)}.json`);
    if (!response.ok) throw new Error(`no scene ${slug}`);
    const parsed = parseScene(response.json, LOCAL_BUDGET);
    if (!parsed) throw new Error(`scene ${slug} has no main.glsl`);
    return parsed;
  }

  const showFromImage = useCallback(() => setFromImage("open"), []);
  const hideFromImage = useCallback(() => setFromImage("closed"), []);

  const stopGenerate = useCallback(() => {
    generating.current = null;
    engine.current?.generateCancel();
  }, []);

  /* ---- a lost context --------------------------------------------------- */

  // The browser can take the WebGL context at any time: a driver reset, a phone
  // putting the tab away, too many contexts open. Everything the engine holds on
  // the GPU is gone with it; the rest stays. The engine drops the GPU half when
  // the context goes and draws on it again when it comes back, and the scene is
  // compiled again, which takes its controls up where they were: values,
  // smoothing, speed and bang counts, with no bang pressed (D559, D842).
  useEffect(() => {
    const element = canvas.current;
    if (!element) return;

    const rebuild = async () => {
      const made = engine.current;
      if (!made) return;
      const now = performance.now();
      lossTimes.current = [...lossTimes.current.filter((t) => now - t < LOSS_WINDOW_MS), now];
      const repeated = lossTimes.current.length >= 2;
      try {
        made.rebind(element);
      } catch (caught) {
        engine.current = null;
        made.free();
        setFatal(String(caught));
        return;
      }
      setRenderer(made.renderer());
      clock.current.last = 0;
      contextLost.current = false;
      setLostContext(false);
      if (repeated) {
        // A scene that makes the browser take the context again and again
        // is not run again by itself; a reload would do the same, so the
        // flag keeps the next load from auto-running it too.
        const current = sceneRef.current;
        if (current) {
          setHeld({ scene: current, why: "context" });
          setCompiling(true);
        }
        return;
      }
      // The last good scene first: a broken edit in the editor keeps its picture.
      const good = goodScene.current;
      if (good) {
        await compile(good);
        if (engine.current !== made) return;
        setControls(JSON.parse(made.controlsJson()) as ControlJson[]);
        setMetaControls(JSON.parse(made.metaJson()) as ControlJson[]);
      }
      const current = sceneRef.current;
      if (current && !(good && sameSources(good, current))) await compile(current);
    };

    const onLost = (event: Event) => {
      // Without this the browser never offers the context back.
      event.preventDefault();
      contextLost.current = true;
      setLostContext(true);
      stopScript();
      engine.current?.lose();
      if (generating.current) {
        generating.current = null;
        engine.current?.generateCancel();
        setGenerate({
          state: "message",
          tone: "info",
          text: "The browser dropped the graphics context, so measuring stopped. Nothing changed. Generate again when the picture is back.",
        });
      }
    };
    const onRestored = () => void rebuild();
    element.addEventListener("webglcontextlost", onLost);
    element.addEventListener("webglcontextrestored", onRestored);
    return () => {
      element.removeEventListener("webglcontextlost", onLost);
      element.removeEventListener("webglcontextrestored", onRestored);
    };
  }, [compile, stopScript]);

  const open = useCallback((next: Scene) => {
    setHeld(null);
    stopGenerate();
    // A preset's picture behind syn_Media belonged to the scene before.
    engine.current?.forgetMedia();
    // Nor do the last scene's slider positions belong to a control of the
    // same name in this one.
    engine.current?.forgetControls();
    setGenerate(null);
    opened.current = null;
    clock.current.time = 0;
    clock.current.frame = 0;
    setConsoleLines([]);
    setActive("main.glsl");
    setScene(next);
    // The address stops naming a scene once another is opened.
    leaveNamedAddress();
  }, [stopGenerate]);

  /** Runs the scene that was held back, on the visitor's say (W-07). */
  const runHeld = useCallback(() => {
    if (!held) return;
    lossTimes.current = [];
    fromAddress.current = null;
    open(held.scene);
  }, [held, open]);

  /** Opens a blank scene without storing it, so the held scene stays what a reload brings (W-07). */
  const openBlank = useCallback(() => {
    lossTimes.current = [];
    setCompiling(false);
    fromAddress.current = BLANK;
    open(BLANK);
  }, [open]);

  const edit = useCallback((file: string, text: string) => {
    setScene((old) => (old ? { ...old, files: { ...old.files, [file]: text } } : old));
  }, []);

  const setControl = useCallback((name: string, values: number[]) => {
    const made = engine.current;
    if (!made) return;
    made.setControl(name, new Float32Array(values));
    setControls(JSON.parse(made.controlsJson()) as ControlJson[]);
  }, []);

  const setMeta = useCallback((name: string, values: number[]) => {
    const made = engine.current;
    if (!made) return;
    made.setMeta(name, new Float32Array(values));
    setMetaControls(JSON.parse(made.metaJson()) as ControlJson[]);
  }, []);

  async function share() {
    if (!scene) return;
    // A short link from the site's Worker (D527); without one, the scene
    // goes in the link's fragment, which needs no server at all.
    setShared({ url: "", copied: false, working: true });
    // Pictures go in the link only while they are small; Export keeps all.
    const { scene: carried, dropped } = forSharing(scene);
    let url: string;
    let problem: string | undefined;
    try {
      // The frame on screen now becomes the link's picture (D565).
      url = await uploadShare(carried, cardFromCanvas(canvas.current));
      // Edited meanwhile, the page is no longer what the link holds.
      if (sceneRef.current === scene) history.replaceState(null, "", new URL(url).pathname);
    } catch (caught) {
      // A link opens only a scene within the share limits (W-05), so one over
      // them gets no link that could not be opened.
      if (!parseScene(carried)) {
        setShared({
          url: "",
          copied: false,
          working: false,
          problem: "This scene is too large for a link (256 KB of text, 16 files). Export keeps it as a zip.",
        });
        return;
      }
      const fragment = await encodeShare(carried);
      url = `${window.location.origin}/play/#${fragment}`;
      problem = String(caught).replace(/^Error: /, "");
      if (sceneRef.current === scene) history.replaceState(null, "", `/play/#${fragment}`);
    }
    const copied = await navigator.clipboard.writeText(url).then(
      () => true,
      () => false,
    );
    setShared({ url, copied, working: false, problem, dropped });
  }

  async function copyShared() {
    if (!shared?.url) return;
    const copied = await navigator.clipboard.writeText(shared.url).then(
      () => true,
      () => false,
    );
    setShared({ ...shared, copied });
  }

  function exportZip() {
    if (!scene) return;
    const link = document.createElement("a");
    link.href = URL.createObjectURL(writeZip(scene));
    link.download = `${scene.title.replace(/[^\w.-]+/g, "-") || "untitled"}.synScene.zip`;
    link.click();
    window.setTimeout(() => URL.revokeObjectURL(link.href), 1000);
  }

  async function importZip(file: File) {
    try {
      open(await readZip(await file.arrayBuffer()));
    } catch (caught) {
      setNotice(`Import: ${String(caught)}`);
    }
  }

  function addFile() {
    if (!scene) return;
    const name = window.prompt("File name (script.js, or a .glsl for PASS_SOURCES)", "script.js");
    if (!name) return;
    if (!validFileName(name) || scene.files[name] !== undefined) {
      setNotice(`${name}: not a new .glsl, .json or .js name`);
      return;
    }
    const starter =
      name === "script.js"
        ? "function setup() {\n}\n\nfunction update(dt) {\n  // setUniform(\"pulse\", Math.sin(TIME));\n}\n"
        : "vec4 renderMain() {\n    return vec4(_uv, 0.5, 1.0);\n}\n";
    setScene({ ...scene, files: { ...scene.files, [name]: starter } });
    setActive(name);
  }

  function removeFile(name: string) {
    if (!scene || name === "main.glsl") return;
    if (!window.confirm(`Remove ${name}?`)) return;
    if (scene.images?.[name] !== undefined) {
      const images = { ...scene.images };
      delete images[name];
      setScene({ ...scene, images });
    } else {
      const files = { ...scene.files };
      delete files[name];
      setScene({ ...scene, files });
    }
    setActive("main.glsl");
  }

  /** A picture for the scene's IMAGES, CUBEMAPS or MEDIA, kept under its own file name. */
  async function addImage(file: File) {
    if (!scene) return;
    const name = imageNameFor(file.name);
    if (!name) {
      setNotice(`${file.name}: a picture must be a .png, .jpg or .jpeg`);
      return;
    }
    if (file.size > MAX_IMAGE_BYTES) {
      setNotice(`${name}: over ${MAX_IMAGE_BYTES / 1024 / 1024} MB, too large for the sandbox`);
      return;
    }
    const data = bytesToBase64(new Uint8Array(await file.arrayBuffer()));
    setScene((old) => (old ? { ...old, images: { ...old.images, [name]: data } } : old));
    setActive(name);
  }

  /** Saves the controls as presets/<name>.json, in the app's format. */
  function savePreset() {
    const made = engine.current;
    if (!scene || !made) return;
    const name = window.prompt("Preset name", "default");
    if (name === null) return;
    if (!validPresetName(name)) {
      setNotice(`${name}: use up to 48 letters, digits, spaces, - _ and .`);
      return;
    }
    try {
      const text = made.capturePreset(name);
      setScene({ ...scene, files: { ...scene.files, [presetFile(name)]: text } });
      setNotice(`Saved preset ${name}`);
    } catch (caught) {
      setNotice(`Preset: ${String(caught)}`);
    }
  }

  /** Applies a preset file's values to the controls. */
  function applyPreset(file: string) {
    const made = engine.current;
    const text = scene?.files[file];
    if (!made || !scene || text === undefined) return;
    try {
      const problems = JSON.parse(made.applyPreset(text, imageBytes(scene))) as string[];
      setControls(JSON.parse(made.controlsJson()) as ControlJson[]);
      setMetaControls(JSON.parse(made.metaJson()) as ControlJson[]);
      setNotice(
        problems.length > 0
          ? `Preset ${presetName(file)}: ${problems.join("; ")}`
          : `Applied preset ${presetName(file)}`,
      );
    } catch (caught) {
      setNotice(`Preset: ${String(caught)}`);
    }
  }

  /** Starts measuring the scene as it is in the editor now. */
  function startGenerate() {
    const made = engine.current;
    if (!scene || !made) return;
    try {
      const first = JSON.parse(
        made.generateStart(scene.title, scene.files, imageBytes(scene)),
      ) as GenerateAnswer;
      const now = performance.now();
      generating.current = { snapshot: scene, started: now, nextAt: 0, shownAt: now };
      if (first.state === "running") setGenerate({ state: "running", progress: first });
    } catch (caught) {
      generating.current = null;
      setGenerate({ state: "message", tone: "error", text: failureMessage(caught, scene) });
    }
  }

  function cancelGenerate() {
    stopGenerate();
    setGenerate({ state: "message", tone: "info", text: "Cancelled. Nothing changed." });
  }

  function changeRow(index: number, next: ReviewRow) {
    setGenerate((old) =>
      old?.state === "review"
        ? {
            ...old,
            problem: undefined,
            rows: old.rows.map((row, at) => (at === index ? next : row)),
          }
        : old,
    );
  }

  /** Puts a compiled change in the editor: an edit like any other, compiled now. */
  function applyFiles(next: Scene) {
    compiledAlready.current = next;
    setScene(next);
    void compile(next);
  }

  /** The kept controls become an edit: autosaved, shared and exported like one. */
  function acceptGenerate() {
    const made = engine.current;
    if (!scene || !made || generate?.state !== "review") return;
    if (!sameSources(scene, generate.snapshot)) return;
    const choices = choicesFrom(generate.rows);
    try {
      const files = JSON.parse(
        made.generateApply(scene.title, scene.files, JSON.stringify(choices)),
      ) as Record<string, string>;
      const after: Scene = { ...scene, files: { ...scene.files, ...files } };
      applyFiles(after);
      setGenerate({
        state: "accepted",
        count: choices.length,
        files: changedFiles(scene, after),
        before: scene,
        after,
      });
    } catch (caught) {
      setGenerate({ ...generate, problem: String(caught).replace(/^Error: /, "") });
    }
  }

  function undoAccepted() {
    if (!scene || generate?.state !== "accepted") return;
    const { scene: restored, lost } = undoGenerate(scene, generate.before, generate.after);
    if (
      lost.length > 0 &&
      !window.confirm(
        `Undo the generated controls? Your edits since then to ${lost.join(", ")} will be lost too.`,
      )
    ) {
      return;
    }
    applyFiles(restored);
    setGenerate({ state: "message", tone: "info", text: "Undone. The files are as they were." });
  }

  function rewind() {
    clock.current.time = 0;
    clock.current.frame = 0;
    try {
      engine.current?.restart();
    } catch (caught) {
      setError(String(caught));
    }
  }

  // Ctrl/Cmd+Enter compiles now.
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (!(event.ctrlKey || event.metaKey)) return;
      if (event.key === "Enter" && sceneRef.current) {
        event.preventDefault();
        void compile(sceneRef.current);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [compile]);

  const errorsByFile = useMemo(() => lineErrors([error, scriptError].filter(Boolean).join("\n")), [
    error,
    scriptError,
  ]);
  const files = scene ? fileOrder(scene.files) : [];
  const images = scene ? Object.keys(scene.images ?? {}).sort() : [];
  const presets = files.flatMap((file) => {
    const name = presetName(file);
    return name === undefined ? [] : [{ file, name }];
  });
  const activeImage = scene?.images?.[active];
  const generateStale =
    generate?.state === "review" && scene !== null && !sameSources(scene, generate.snapshot);
  const generateNotes = [
    ...(scene?.files["script.js"] !== undefined
      ? [
          "This scene has a script, which does not run while measuring: its uniforms stay at zero, so a number that only matters through them may measure low.",
        ]
      : []),
    ...(scene && usesIncludes(scene)
      ? ["Adding them writes the included code into the file that includes it, as the app's copy does."]
      : []),
  ];

  /* ---- pointer ---------------------------------------------------------- */

  function pointer(event: React.PointerEvent<HTMLCanvasElement>, kind: "move" | "down" | "up") {
    const element = event.currentTarget;
    const box = element.getBoundingClientRect();
    const x = ((event.clientX - box.left) / box.width) * element.width;
    const y = (1 - (event.clientY - box.top) / box.height) * element.height;
    const m = mouse.current;
    m.x = x;
    m.y = y;
    const slot = event.button === 2 ? 1 : event.button === 1 ? 2 : 0;
    if (kind === "down") {
      element.setPointerCapture(event.pointerId);
      m.held[slot] = 1;
      m.cx = x;
      m.cy = y;
    } else if (kind === "up") {
      m.held[slot] = 0;
    }
  }

  /* ---- layout ----------------------------------------------------------- */

  if (fatal) {
    return (
      <div className="mx-auto max-w-2xl px-6 py-24">
        <h1 className="font-display text-2xl text-text">The sandbox could not start</h1>
        <p className="mt-4 text-secondary">
          It needs WebGL2 and WebAssembly. The browser said:
        </p>
        <pre className="mt-3 whitespace-pre-wrap border border-hairline bg-panel p-4 font-mono text-sm text-bright">
          {fatal}
        </pre>
        <p className="mt-4 text-secondary">
          If this page worked before, the download may have failed.{" "}
          <button type="button" className="underline" onClick={() => window.location.reload()}>
            Reload
          </button>
        </p>
      </div>
    );
  }

  return (
    <div className={`grid min-h-[calc(100dvh-4rem)] grid-cols-1 border-t border-hairline lg:h-[calc(100dvh-4rem)] lg:grid-cols-[minmax(0,1.1fr)_minmax(0,1fr)] ${visitor ? "lg:grid-rows-[auto_minmax(0,1fr)]" : "lg:grid-rows-[minmax(0,1fr)]"}`}>
      {fromImage !== "unmounted" ? (
        <Suspense fallback={null}>
          <FromImagePanel
            open={fromImage === "open"}
            onClose={hideFromImage}
            onScene={open}
            onSignedIn={showFromImage}
          />
        </Suspense>
      ) : null}
      {visitor ? (
        <aside
          aria-label="About this shared scene"
          data-testid="play-visitor"
          className="bg-panel border-hairline flex flex-wrap items-center gap-x-4 gap-y-2 border-b px-3 py-2.5 text-[14px] leading-snug lg:col-span-2"
        >
          <p className="text-bright min-w-0 flex-1 basis-64">
            Someone shared this scene with you. It moves with sound: let it hear yours, move its
            controls, or change its code. The one they made stays as it is.
          </p>
          <button type="button" className={BUTTON} onClick={() => void chooseAudio("mic")}>
            Use my microphone
          </button>
          {tabAudio ? (
            <button type="button" className={BUTTON} onClick={() => setTabShare({ state: "ask" })}>
              Use another tab
            </button>
          ) : null}
          <Link
            href="/"
            prefetch={false}
            className="text-accent-text hover:text-text underline underline-offset-[3px]"
          >
            What is Strobe?
          </Link>
          <button
            type="button"
            aria-label="Hide this note"
            onClick={() => setVisitor(false)}
            className="text-label hover:text-text px-1"
          >
            ×
          </button>
        </aside>
      ) : null}
      {/* The picture, its transport, its controls. */}
      <section className="flex min-h-0 flex-col border-hairline lg:border-r" aria-label="Preview">
        <div className="flex flex-wrap items-center gap-2 border-b border-hairline px-3 py-2">
          <label className="sr-only" htmlFor="play-scene">
            Open a scene
          </label>
          <select
            id="play-scene"
            className={SELECT}
            value=""
            onChange={(event) => {
              const slug = event.target.value;
              if (slug === "") return;
              if (slug === "-new") open({ ...BLANK, files: { ...BLANK.files } });
              else void fetchScene(slug).then(open, (e) => setNotice(String(e)));
            }}
          >
            <option value="">Open…</option>
            <option value="-new">New scene</option>
            <optgroup label="Library">
              {library.map((item) => (
                <option key={item.slug} value={item.slug}>
                  {item.title}
                </option>
              ))}
            </optgroup>
          </select>
          <button type="button" className={BUTTON} onClick={showFromImage}>
            From image
          </button>
          <button type="button" className={BUTTON} onClick={() => setPlaying((p) => !p)}>
            {playing ? "Pause" : "Play"}
          </button>
          <button type="button" className={BUTTON} onClick={rewind}>
            Rewind
          </button>
          <label className="sr-only" htmlFor="play-audio">
            Audio source
          </label>
          <select
            id="play-audio"
            className={SELECT}
            value={audioMode}
            onChange={(event) => {
              const mode = event.target.value as AudioMode;
              if (mode === "file") document.getElementById("play-audio-file")?.click();
              else if (mode === "tab") setTabShare({ state: "ask" });
              else void chooseAudio(mode);
            }}
          >
            <option value="synthetic">Audio: 120 BPM test</option>
            <option value="mic">Audio: microphone</option>
            {tabAudio ? <option value="tab">Audio: another tab…</option> : null}
            <option value="file">Audio: a file…</option>
            <option value="silent">Audio: silent</option>
            {tabAudio === false ? (
              <option disabled>Another tab: desktop Chrome or Edge</option>
            ) : null}
          </select>
          <input
            id="play-audio-file"
            type="file"
            accept="audio/*"
            className="hidden"
            onChange={(event) => {
              const file = event.target.files?.[0];
              if (file) void chooseAudio("file", file);
              event.target.value = "";
            }}
          />
          <button
            type="button"
            className={BUTTON}
            onClick={() => void canvas.current?.requestFullscreen()}
          >
            Fullscreen
          </button>
          <span className="ml-auto font-mono text-[11px] text-label" title={renderer}>
            {fps} fps
          </span>
        </div>
        {tabShare ? (
          <div
            data-testid="play-tab-audio"
            className="flex flex-wrap items-center gap-x-3 gap-y-2 border-b border-accent bg-panel-raised px-3 py-2.5 text-[13px] leading-snug"
          >
            <p className="min-w-0 flex-1 basis-64 text-bright" role="status">
              {tabShareText(tabShare)}
            </p>
            <button
              type="button"
              className={BUTTON}
              disabled={tabShare.state === "opening"}
              onClick={() => void shareTab()}
            >
              {tabShare.state === "ask" || tabShare.state === "opening" ? "Choose a tab" : "Try again"}
            </button>
            <button
              type="button"
              aria-label="Close tab audio"
              onClick={() => setTabShare(null)}
              className="px-1 text-label hover:text-text"
            >
              ×
            </button>
          </div>
        ) : null}
        <div className="relative aspect-video w-full bg-black lg:aspect-auto lg:min-h-0 lg:flex-3">
          <canvas
            ref={canvas}
            className="absolute inset-0 size-full touch-none"
            onPointerMove={(e) => pointer(e, "move")}
            onPointerDown={(e) => pointer(e, "down")}
            onPointerUp={(e) => pointer(e, "up")}
            onContextMenu={(e) => e.preventDefault()}
          />
          {!scene ? (
            <p className="absolute inset-0 grid place-items-center font-mono text-xs text-label">
              Loading the engine…
            </p>
          ) : null}
          {stopped ? (
            <div
              className="absolute inset-0 grid place-items-center bg-black p-4 text-center font-mono text-xs text-white"
              role="alert"
              data-testid="play-engine-stopped"
            >
              <div className="max-w-md">
                <p className="text-sm">The engine stopped</p>
                <p className="mt-2">
                  Something went wrong inside it and it cannot draw any more. Your scene is
                  saved in this browser; reload to carry on.
                </p>
                <pre className="mt-2 max-h-24 overflow-auto whitespace-pre-wrap text-left opacity-70">
                  {stopped}
                </pre>
                <button type="button" className={`${BUTTON} mt-3`} onClick={() => window.location.reload()}>
                  Reload
                </button>
              </div>
            </div>
          ) : null}
          {lostContext ? (
            <p
              className="absolute inset-0 grid place-items-center bg-black p-4 text-center font-mono text-xs text-white"
              role="status"
              data-testid="play-context-lost"
            >
              The browser dropped the picture&apos;s graphics context and should give it back
              shortly. Your scene is saved; if this stays, reload the page.
            </p>
          ) : null}
        </div>
        <div className="min-h-0 overflow-y-auto border-t border-hairline lg:flex-2">
          <div className="flex flex-wrap items-center gap-2 border-b border-hairline px-4 py-2">
            <h2 className="mr-auto font-mono text-[11px] uppercase tracking-widest text-bright">
              Controls
            </h2>
            <label className="sr-only" htmlFor="play-preset">
              Apply a preset
            </label>
            <select
              id="play-preset"
              className={SELECT}
              value=""
              disabled={presets.length === 0}
              onChange={(event) => {
                if (event.target.value) applyPreset(event.target.value);
              }}
            >
              <option value="">{presets.length === 0 ? "No presets" : "Preset…"}</option>
              {presets.map((preset) => (
                <option key={preset.file} value={preset.file}>
                  {preset.name}
                </option>
              ))}
            </select>
            <button type="button" className={BUTTON} onClick={savePreset}>
              Save preset
            </button>
            <button
              type="button"
              className={BUTTON}
              disabled={!scene || lostContext || generate?.state === "running"}
              title="Measure the numbers in this scene's code, while it plays, and propose the ones that change the picture as controls. Nothing changes until you add them."
              onClick={startGenerate}
            >
              {authored > 0 ? "Add generated controls" : "Generate controls"}
            </button>
          </div>
          {generate ? (
            <GeneratePanel
              state={generate}
              stale={generateStale}
              notes={generateNotes}
              cancel={cancelGenerate}
              dismiss={() => setGenerate(null)}
              changeRow={changeRow}
              accept={acceptGenerate}
              undo={undoAccepted}
            />
          ) : null}
          <ControlsPanel controls={controls} set={setControl} />
          {/* The app's meta controls: output-wide, kept across scenes (D841). */}
          <Disclosure summary="Meta" className="border-b border-hairline">
            <div data-testid="play-meta">
              <ControlsPanel controls={metaControls} set={setMeta} prefix="meta" />
            </div>
          </Disclosure>
        </div>
      </section>

      {/* The files. */}
      {/* On a phone the editor scrolls inside itself; at its full length a scene put everything under it many screens down. */}
      <section className="flex h-[80svh] min-h-96 flex-col lg:h-auto lg:min-h-0" aria-label="Editor">
        <div className="flex flex-wrap items-center gap-2 border-b border-hairline px-3 py-2">
          <label className="sr-only" htmlFor="play-title">
            Scene name
          </label>
          <input
            id="play-title"
            value={scene?.title ?? ""}
            onChange={(event) => {
              const title = event.target.value.slice(0, 80);
              opened.current = scene ? { ...scene, title } : null;
              setScene((old) => (old ? { ...old, title } : old));
            }}
            className="min-w-48 flex-1 border border-transparent bg-transparent px-1 py-1 font-display text-base text-text hover:border-hairline focus:border-accent focus:outline-none"
          />
          <button type="button" className={BUTTON} onClick={() => scene && void compile(scene)}>
            Compile
          </button>
          <label className="flex items-center gap-1.5 font-mono text-[11px] uppercase tracking-[0.08em] text-label">
            <input
              type="checkbox"
              checked={autoCompile}
              onChange={(event) => setAutoCompile(event.target.checked)}
              className="accent-accent"
            />
            Auto
          </label>
          <button type="button" className={BUTTON} onClick={() => void share()}>
            Share
          </button>
          <button type="button" className={BUTTON} onClick={exportZip}>
            Export
          </button>
          <label className={`${BUTTON} cursor-pointer`}>
            Import
            <input
              type="file"
              accept=".zip"
              className="hidden"
              onChange={(event) => {
                const file = event.target.files?.[0];
                if (file) void importZip(file);
                event.target.value = "";
              }}
            />
          </label>
        </div>
        {shared ? (
          <div
            className="flex flex-col gap-2 border-b border-accent bg-panel-raised px-3 py-3"
            role="status"
            aria-live="polite"
          >
            <div className="flex items-center justify-between gap-3">
              <span className="font-mono text-[11px] tracking-widest text-accent-text uppercase">
                {shared.working
                  ? "Making a link…"
                  : shared.problem
                    ? "Long link (the scene is inside it)"
                    : shared.copied
                      ? "Share link copied"
                      : "Share link"}
              </span>
              <button
                type="button"
                aria-label="Close"
                onClick={() => setShared(null)}
                className="px-1 text-label hover:text-text"
              >
                ×
              </button>
            </div>
            {shared.working ? null : (
              <div className="flex gap-2">
                <input
                  readOnly
                  value={shared.url}
                  aria-label="Share link"
                  onFocus={(event) => event.currentTarget.select()}
                  className="min-w-0 flex-1 border border-hairline-strong bg-ground px-2 py-1.5 font-mono text-xs text-text"
                />
                <button type="button" className={BUTTON} onClick={() => void copyShared()}>
                  {shared.copied ? "Copied" : "Copy"}
                </button>
              </div>
            )}
            {shared.problem ? (
              <p className="text-xs text-secondary">
                A short link could not be made: {shared.problem}. This link works anywhere, but
                it is long.
              </p>
            ) : null}
            {shared.dropped && shared.dropped.length > 0 ? (
              <p className="text-xs text-secondary">
                Left out of the link, which carries {SHARE_IMAGE_BYTES / 1024} KB of pictures
                at most: {shared.dropped.join(", ")}. Export keeps them.
              </p>
            ) : null}
          </div>
        ) : null}
        <div className="flex items-stretch overflow-x-auto border-b border-hairline" role="tablist">
          {files.map((name) => {
            const broken = (errorsByFile.get(name)?.length ?? 0) > 0;
            return (
              <div
                key={name}
                className={`flex items-center border-r border-hairline ${name === active ? "bg-panel" : ""}`}
              >
                <button
                  type="button"
                  role="tab"
                  aria-selected={name === active}
                  onClick={() => setActive(name)}
                  className={`px-3 py-2 font-mono text-xs ${name === active ? "text-accent-text" : "text-secondary hover:text-text"}`}
                >
                  {name}
                  {broken ? <span className="ml-1.5 text-magenta">●</span> : null}
                </button>
                {name !== "main.glsl" ? (
                  <button
                    type="button"
                    aria-label={`Remove ${name}`}
                    onClick={() => removeFile(name)}
                    className="pr-2 text-xs text-mute hover:text-magenta"
                  >
                    ×
                  </button>
                ) : null}
              </div>
            );
          })}
          {images.map((name) => (
            <div
              key={name}
              className={`flex items-center border-r border-hairline ${name === active ? "bg-panel" : ""}`}
            >
              <button
                type="button"
                role="tab"
                aria-selected={name === active}
                onClick={() => setActive(name)}
                className={`px-3 py-2 font-mono text-xs ${name === active ? "text-accent-text" : "text-secondary hover:text-text"}`}
              >
                {name}
              </button>
              <button
                type="button"
                aria-label={`Remove ${name}`}
                onClick={() => removeFile(name)}
                className="pr-2 text-xs text-mute hover:text-magenta"
              >
                ×
              </button>
            </div>
          ))}
          <button
            type="button"
            onClick={addFile}
            aria-label="Add a file"
            className="px-3 font-mono text-sm text-label hover:text-accent-text"
          >
            +
          </button>
          <label
            className="flex cursor-pointer items-center px-3 font-mono text-[11px] uppercase tracking-[0.08em] text-label hover:text-accent-text"
            title="Pictures for the scene's IMAGES, CUBEMAPS faces or MEDIA (.png or .jpg); choose several at once for a cube map's six faces"
          >
            Add image
            <input
              type="file"
              accept="image/png,image/jpeg"
              multiple
              className="hidden"
              onChange={(event) => {
                for (const file of Array.from(event.target.files ?? [])) void addImage(file);
                event.target.value = "";
              }}
            />
          </label>
        </div>
        <div className="min-h-0 flex-1">
          {scene && activeImage !== undefined ? (
            <div className="grid h-full place-items-center overflow-auto bg-panel p-4">
              {/* eslint-disable-next-line @next/next/no-img-element -- a data: URI of the visitor's own file */}
              <img
                src={`data:${/\.png$/i.test(active) ? "image/png" : "image/jpeg"};base64,${activeImage}`}
                alt={`${active}, a picture in this scene`}
                className="max-h-full max-w-full"
              />
            </div>
          ) : scene ? (
            <CodeEditor
              file={active}
              text={scene.files[active] ?? ""}
              errors={errorsByFile.get(active) ?? []}
              onChange={edit}
            />
          ) : null}
        </div>
        <div
          className="max-h-48 min-h-16 overflow-y-auto border-t border-hairline bg-panel px-4 py-2 font-mono text-xs"
          aria-live="polite"
        >
          {held ? (
            <div className="mb-2 flex flex-wrap items-center gap-3 text-[#f5c26b]" role="alert" data-testid="play-held">
              <span>
                {held.why === "crash"
                  ? "The last run of your scene did not finish, so it was not started. It is still saved."
                  : "The browser took the graphics context again and again while your scene ran, so it was not started again. It is still saved."}
              </span>
              <button type="button" className={BUTTON} onClick={runHeld}>
                Run again
              </button>
              <button type="button" className={BUTTON} onClick={openBlank}>
                Open blank
              </button>
            </div>
          ) : null}
          {notice ? (
            <p className="flex justify-between gap-3 text-accent-text">
              <span>{notice}</span>
              <button type="button" onClick={() => setNotice(null)} aria-label="Dismiss">
                ×
              </button>
            </p>
          ) : null}
          {notes.map((note) => (
            <p key={note} className="text-[#f5c26b]">
              {note}
            </p>
          ))}
          {error ? <pre className="whitespace-pre-wrap text-magenta">{error}</pre> : null}
          {scriptError ? (
            <pre className="whitespace-pre-wrap text-magenta">{scriptError}</pre>
          ) : null}
          {!error && !scriptError ? (
            <p className="text-label">
              {lostContext
                ? "Waiting for the graphics context"
                : compiledOnce
                  ? `Compiled · ${renderer} · Ctrl+Enter compiles now`
                  : slowStart
                    ? "Still downloading the engine. If nothing changes in a minute, reload the page."
                    : "Starting the engine…"}
            </p>
          ) : null}
          {consoleLines.map((line, index) => (
            <p
              // Lines are appended and never reordered.
               
              key={index}
              className={
                line.level === "error"
                  ? "text-magenta"
                  : line.level === "warn"
                    ? "text-[#f5c26b]"
                    : "text-secondary"
              }
            >
              {line.text}
            </p>
          ))}
        </div>
      </section>
    </div>
  );
}
