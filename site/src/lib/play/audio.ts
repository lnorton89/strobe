/*
 * Live audio for the /play page: the microphone, the sound of another tab or
 * the screen (D1280), or an audio file the visitor picks, mixed to mono and
 * handed to the engine's analyser — the same strobe-audio DSP the app runs on
 * a capture device (D524).
 *
 * An AudioWorklet copies each 128-sample block to the page, which batches
 * them and pushes once per frame. A file also plays out of the speakers; the
 * microphone does not, so it cannot feed back, and neither does a shared tab,
 * which goes on playing its own sound.
 */

/**
 * The tap's worklet, a file of the site's own (public/). It cannot be a Blob:
 * a worklet is a script to the page's content policy, whose script-src has no
 * blob: (W-08), so one made from a Blob is refused and no live audio starts.
 */
const WORKLET_URL = "/strobe-tap.js";

export type LiveAudio = {
  sampleRate: number;
  /** The samples gathered since the last call, oldest first. */
  drain(): Float32Array;
  /** The element playing a file, for its play/pause controls. */
  element?: HTMLAudioElement;
  stop(): void;
};

/** Most samples kept between frames: a second, if the page stalls. */
const MAX_PENDING = 48_000;

async function tap(
  context: AudioContext,
  source: AudioNode,
  audible: boolean,
): Promise<Omit<LiveAudio, "stop" | "element">> {
  await context.audioWorklet.addModule(WORKLET_URL);
  const node = new AudioWorkletNode(context, "strobe-tap", { numberOfOutputs: 0 });
  let pending: Float32Array[] = [];
  let length = 0;
  node.port.onmessage = (event: MessageEvent<Float32Array>) => {
    pending.push(event.data);
    length += event.data.length;
    while (length > MAX_PENDING && pending.length > 1) {
      length -= pending.shift()?.length ?? 0;
    }
  };
  source.connect(node);
  if (audible) source.connect(context.destination);
  return {
    sampleRate: context.sampleRate,
    drain() {
      const out = new Float32Array(length);
      let at = 0;
      for (const block of pending) {
        out.set(block, at);
        at += block.length;
      }
      pending = [];
      length = 0;
      return out;
    },
  };
}

/** What a visitor is told when the browser lacks the parts live audio needs. */
export const NO_LIVE_AUDIO = "this browser cannot do live audio";

function canDoLiveAudio(): boolean {
  return (
    typeof AudioContext !== "undefined" &&
    typeof AudioWorkletNode !== "undefined" &&
    typeof Blob !== "undefined"
  );
}

/**
 * The microphone. Throws if the visitor refuses it or there is none, and when
 * the audio tap fails after permission was given the stream's tracks are
 * stopped and the context closed, so the browser's recording mark goes out.
 */
export async function openMicrophone(): Promise<LiveAudio> {
  if (!canDoLiveAudio() || !navigator.mediaDevices?.getUserMedia) throw new Error(NO_LIVE_AUDIO);
  const stream = await navigator.mediaDevices.getUserMedia({
    audio: { echoCancellation: false, noiseSuppression: false, autoGainControl: false },
  });
  const release = () => {
    for (const track of stream.getTracks()) track.stop();
  };
  let context: AudioContext | undefined;
  try {
    context = new AudioContext();
    const live = await tap(context, context.createMediaStreamSource(stream), false);
    const opened = context;
    return {
      ...live,
      stop() {
        release();
        void opened.close();
      },
    };
  } catch (caught) {
    release();
    await context?.close().catch(() => undefined);
    throw caught;
  }
}

/** Why sharing a tab gave no sound, where the page has something to say about it. */
export class TabAudioError extends Error {
  constructor(readonly reason: "cancelled" | "no-audio" | "ended") {
    super(`tab audio: ${reason}`);
    this.name = "TabAudioError";
  }
}

/** The `getDisplayMedia` options TypeScript's DOM library does not have yet. */
type ShareOptions = DisplayMediaStreamOptions & {
  controller?: unknown;
  monitorTypeSurfaces?: "include" | "exclude";
  selfBrowserSurface?: "include" | "exclude";
  systemAudio?: "include" | "exclude";
};

type Controller = { setFocusBehavior?(behaviour: string): void };

/**
 * Whether this browser shares a tab's sound. Firefox and Safari have
 * `getDisplayMedia` and answer it with a picture alone, without an error, so
 * its presence says nothing. `suppressLocalAudioPlayback` is a constraint only
 * captured sound has, and the browsers that name it are the ones that capture
 * it (D1280).
 */
export function canShareTabAudio(): boolean {
  if (!canDoLiveAudio()) return false;
  const devices = typeof navigator === "undefined" ? undefined : navigator.mediaDevices;
  if (typeof devices?.getDisplayMedia !== "function") return false;
  const known = devices.getSupportedConstraints?.() as Record<string, boolean> | undefined;
  return known?.suppressLocalAudioPlayback === true;
}

/** Keeps the visitor on this page: Chrome otherwise brings the shared tab to the front. */
function stayHere(): Controller | undefined {
  const Make = (globalThis as { CaptureController?: new () => Controller }).CaptureController;
  if (!Make) return undefined;
  try {
    const controller = new Make();
    controller.setFocusBehavior?.("no-focus-change");
    return controller;
  } catch {
    return undefined;
  }
}

/**
 * The sound of another tab, or of the screen where the browser offers it.
 * `getDisplayMedia` cannot be asked for sound alone, so the picture's track is
 * stopped as soon as it arrives and nothing reads it. The sound is analysed
 * and not played: the shared tab is still playing it.
 *
 * Call it from a click. Throws a `TabAudioError` when the visitor closes the
 * picker, shares without the sound, or stops sharing before it has started.
 * `onEnded` runs when the sharing ends by any hand but this page's: the
 * browser's own bar, or the shared tab closing. Everything is released first.
 */
export async function openTabAudio(onEnded: () => void): Promise<LiveAudio> {
  if (!canShareTabAudio()) throw new Error(NO_LIVE_AUDIO);
  const controller = stayHere();
  const options: ShareOptions = {
    video: { displaySurface: "browser" },
    audio: {
      echoCancellation: false,
      noiseSuppression: false,
      autoGainControl: false,
      suppressLocalAudioPlayback: false,
    } as MediaTrackConstraints,
    monitorTypeSurfaces: "include",
    selfBrowserSurface: "exclude",
    systemAudio: "include",
    ...(controller ? { controller } : {}),
  };
  let stream: MediaStream;
  try {
    stream = await navigator.mediaDevices.getDisplayMedia(options);
  } catch (caught) {
    // The operating system refusing has the same name as the visitor closing
    // the picker, and only the message tells them apart.
    const refused = caught as { name?: unknown; message?: unknown } | null;
    if (refused?.name === "NotAllowedError" && !/system/i.test(String(refused.message))) {
      throw new TabAudioError("cancelled");
    }
    throw caught;
  }
  for (const track of stream.getVideoTracks()) track.stop();
  const [sound] = stream.getAudioTracks();
  if (!sound) throw new TabAudioError("no-audio");

  let context: AudioContext | undefined;
  let started = false;
  const release = async () => {
    sound.removeEventListener("ended", ended);
    for (const track of stream.getTracks()) track.stop();
    await context?.close().catch(() => undefined);
  };
  const ended = () => {
    if (!started) return;
    void release();
    onEnded();
  };
  sound.addEventListener("ended", ended);
  try {
    context = new AudioContext();
    const live = await tap(context, context.createMediaStreamSource(stream), false);
    if (sound.readyState === "ended") throw new TabAudioError("ended");
    started = true;
    return { ...live, stop: () => void release() };
  } catch (caught) {
    await release();
    throw caught;
  }
}

/** An audio file, played on a loop; a failure frees the object URL, the element and the context. */
export async function openFile(file: File): Promise<LiveAudio> {
  if (!canDoLiveAudio()) throw new Error(NO_LIVE_AUDIO);
  const url = URL.createObjectURL(file);
  const element = new Audio(url);
  element.loop = true;
  let context: AudioContext | undefined;
  const release = () => {
    element.pause();
    URL.revokeObjectURL(url);
  };
  try {
    context = new AudioContext();
    const live = await tap(context, context.createMediaElementSource(element), true);
    await element.play();
    const opened = context;
    return {
      ...live,
      element,
      stop() {
        release();
        void opened.close();
      },
    };
  } catch (caught) {
    release();
    await context?.close().catch(() => undefined);
    throw caught;
  }
}
