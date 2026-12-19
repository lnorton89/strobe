/*
 * Live audio for the /play page: the microphone, or an audio file the
 * visitor picks, mixed to mono and handed to the engine's analyser — the
 * same strobe-audio DSP the app runs on a capture device (D524).
 *
 * An AudioWorklet copies each 128-sample block to the page, which batches
 * them and pushes once per frame. A file also plays out of the speakers; the
 * microphone does not, so it cannot feed back.
 */

const WORKLET = `
class StrobeTap extends AudioWorkletProcessor {
  process(inputs) {
    const input = inputs[0];
    if (input && input.length > 0) {
      const frames = input[0].length;
      const mono = new Float32Array(frames);
      for (const channel of input) {
        for (let i = 0; i < frames; i += 1) mono[i] += channel[i] / input.length;
      }
      this.port.postMessage(mono, [mono.buffer]);
    }
    return true;
  }
}
registerProcessor("strobe-tap", StrobeTap);
`;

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
  const url = URL.createObjectURL(new Blob([WORKLET], { type: "text/javascript" }));
  try {
    await context.audioWorklet.addModule(url);
  } finally {
    URL.revokeObjectURL(url);
  }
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
