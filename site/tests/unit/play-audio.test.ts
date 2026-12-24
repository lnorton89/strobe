import { afterEach, describe, expect, it, vi } from "vitest";
import { NO_LIVE_AUDIO, canShareTabAudio, openFile, openMicrophone, openTabAudio } from "../../src/lib/play/audio";

/*
 * What happens to the microphone and the audio context when the tap fails
 * after the visitor said yes (W-09): the tracks stop, the context closes, so
 * the browser's recording mark goes out. The browser's parts are fakes.
 */

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

function fakes(failAt: "worklet" | "none") {
  const stopped: string[] = [];
  const track = { stop: () => stopped.push("track") };
  class FakeContext {
    sampleRate = 48_000;
    destination = {};
    audioWorklet = {
      addModule: () =>
        failAt === "worklet" ? Promise.reject(new Error("no worklet")) : Promise.resolve(),
    };
    createMediaStreamSource() {
      return { connect: () => undefined };
    }
    createMediaElementSource() {
      return { connect: () => undefined };
    }
    close() {
      stopped.push("context");
      return Promise.resolve();
    }
  }
  class FakeNode {
    port: { onmessage: unknown } = { onmessage: null };
  }
  vi.stubGlobal("AudioContext", FakeContext);
  vi.stubGlobal("AudioWorkletNode", FakeNode);
  vi.stubGlobal("navigator", {
    mediaDevices: { getUserMedia: () => Promise.resolve({ getTracks: () => [track] }) },
  });
  vi.spyOn(URL, "createObjectURL").mockReturnValue("blob:x");
  vi.spyOn(URL, "revokeObjectURL").mockReturnValue(undefined);
  return stopped;
}

describe("live audio", () => {
  it("stops the microphone's tracks and closes the context when the tap fails", async () => {
    const stopped = fakes("worklet");
    await expect(openMicrophone()).rejects.toThrow("no worklet");
    expect(stopped, "the recording mark goes out").toEqual(["track", "context"]);
  });

  it("says so when the browser has no live audio", async () => {
    vi.stubGlobal("AudioContext", undefined);
    await expect(openMicrophone()).rejects.toThrow(NO_LIVE_AUDIO);
    await expect(openFile(new File([], "a.wav"))).rejects.toThrow(NO_LIVE_AUDIO);
  });

  it("stops what it opened when it is stopped after a good start", async () => {
    const stopped = fakes("none");
    const live = await openMicrophone();
    live.stop();
    expect(stopped, "track then context").toEqual(["track", "context"]);
  });
});

/*
 * Another tab's sound (D1280): each way the visitor can answer the browser's
 * picker, or leave it, with a fake `getDisplayMedia`.
 */

class FakeTrack extends EventTarget {
  readyState = "live";
  stops = 0;
  constructor(readonly kind: "audio" | "video") {
    super();
  }
  stop() {
    this.stops += 1;
    this.readyState = "ended";
  }
  /** What the browser does when sharing stops from its own bar. */
  endFromOutside() {
    this.readyState = "ended";
    this.dispatchEvent(new Event("ended"));
  }
}

function tabFakes({
  answer,
  constraints = { suppressLocalAudioPlayback: true },
  worklet = () => Promise.resolve(),
}: {
  answer: FakeTrack[] | DOMException;
  constraints?: Record<string, boolean>;
  worklet?: () => Promise<void>;
}) {
  const seen = {
    open: 0,
    read: [] as string[],
    outputs: [] as unknown[],
    options: undefined as Record<string, unknown> | undefined,
    focus: [] as string[],
  };
  const tracks = Array.isArray(answer) ? answer : [];
  class FakeContext {
    sampleRate = 44_100;
    destination = "speakers";
    audioWorklet = { addModule: worklet };
    constructor() {
      seen.open += 1;
    }
    createMediaStreamSource() {
      seen.read.push(...tracks.filter((track) => track.readyState === "live").map((track) => track.kind));
      return { connect: (to: unknown) => seen.outputs.push(to) };
    }
    close() {
      seen.open -= 1;
      return Promise.resolve();
    }
  }
  class FakeNode {
    port: { onmessage: unknown } = { onmessage: null };
  }
  class FakeController {
    setFocusBehavior(behaviour: string) {
      seen.focus.push(behaviour);
    }
  }
  vi.stubGlobal("AudioContext", FakeContext);
  vi.stubGlobal("AudioWorkletNode", FakeNode);
  vi.stubGlobal("CaptureController", FakeController);
  vi.stubGlobal("navigator", {
    mediaDevices: {
      getSupportedConstraints: () => constraints,
      getDisplayMedia: (options: Record<string, unknown>) => {
        seen.options = options;
        if (!Array.isArray(answer)) return Promise.reject(answer);
        return Promise.resolve({
          getTracks: () => tracks,
          getAudioTracks: () => tracks.filter((track) => track.kind === "audio"),
          getVideoTracks: () => tracks.filter((track) => track.kind === "video"),
        });
      },
    },
  });
  return seen;
}

const never = () => {
  throw new Error("onEnded was not expected");
};

describe("another tab's sound", () => {
  it("is offered only where the browser captures sound, not wherever getDisplayMedia exists", () => {
    tabFakes({ answer: [] });
    expect(canShareTabAudio(), "Chrome and Edge").toBe(true);
    tabFakes({ answer: [], constraints: { echoCancellation: true } });
    expect(canShareTabAudio(), "Firefox and Safari share a picture alone").toBe(false);
    vi.stubGlobal("navigator", { mediaDevices: { getUserMedia: () => undefined } });
    expect(canShareTabAudio(), "a phone has no getDisplayMedia").toBe(false);
    vi.stubGlobal("navigator", {});
    expect(canShareTabAudio(), "an insecure page has no mediaDevices").toBe(false);
  });

  it("stops the picture before anything reads the stream, and plays nothing back", async () => {
    const [video, audio] = [new FakeTrack("video"), new FakeTrack("audio")];
    const seen = tabFakes({ answer: [video, audio] });
    const live = await openTabAudio(never);
    expect(video.stops, "the picture is stopped").toBe(1);
    expect(audio.stops, "the sound is not").toBe(0);
    expect(seen.read, "only the sound was live when the stream was read").toEqual(["audio"]);
    expect(seen.outputs, "connected to the tap alone").toHaveLength(1);
    expect(seen.outputs, "never to the speakers").not.toContain("speakers");
    expect(live.sampleRate).toBe(44_100);
    expect(seen.focus, "the visitor stays on this page").toEqual(["no-focus-change"]);
    expect(seen.options?.controller, "the controller goes with the request").toBeDefined();
    expect(seen.options?.audio, "the tab goes on playing").toMatchObject({ suppressLocalAudioPlayback: false });
  });

  it("says the picker was closed, with nothing left open", async () => {
    const seen = tabFakes({ answer: new DOMException("Permission denied", "NotAllowedError") });
    await expect(openTabAudio(never)).rejects.toMatchObject({ reason: "cancelled" });
    expect(seen.open, "no context").toBe(0);
  });

  it("passes on a refusal by the operating system, which is not a closed picker", async () => {
    tabFakes({ answer: new DOMException("Permission denied by system", "NotAllowedError") });
    await expect(openTabAudio(never)).rejects.toThrow("Permission denied by system");
  });

  it("says when the share came without its sound, and stops the picture", async () => {
    const video = new FakeTrack("video");
    const seen = tabFakes({ answer: [video] });
    await expect(openTabAudio(never)).rejects.toMatchObject({ reason: "no-audio" });
    expect(video.readyState, "the browser's sharing bar goes away").toBe("ended");
    expect(seen.open, "no context").toBe(0);
  });

  it("releases everything and says so once when the visitor stops sharing", async () => {
    const audio = new FakeTrack("audio");
    const seen = tabFakes({ answer: [new FakeTrack("video"), audio] });
    const onEnded = vi.fn();
    await openTabAudio(onEnded);
    expect(seen.open, "listening").toBe(1);
    audio.endFromOutside();
    audio.endFromOutside();
    expect(onEnded).toHaveBeenCalledTimes(1);
    expect(seen.open, "the context is closed").toBe(0);
  });

  it("stops every track and closes the context when another source is chosen", async () => {
    const tracks = [new FakeTrack("video"), new FakeTrack("audio")];
    const seen = tabFakes({ answer: tracks });
    const live = await openTabAudio(never);
    live.stop();
    expect(tracks.map((track) => track.readyState)).toEqual(["ended", "ended"]);
    expect(seen.open, "no context left").toBe(0);
    tracks[1]?.endFromOutside();
  });

  it("does not start on a share that stopped while it was opening", async () => {
    const audio = new FakeTrack("audio");
    const seen = tabFakes({
      answer: [new FakeTrack("video"), audio],
      worklet: () => {
        audio.endFromOutside();
        return Promise.resolve();
      },
    });
    await expect(openTabAudio(never)).rejects.toMatchObject({ reason: "ended" });
    expect(seen.open, "no context left").toBe(0);
  });

  it("releases the share when the tap fails", async () => {
    const tracks = [new FakeTrack("video"), new FakeTrack("audio")];
    const seen = tabFakes({ answer: tracks, worklet: () => Promise.reject(new Error("no worklet")) });
    await expect(openTabAudio(never)).rejects.toThrow("no worklet");
    expect(tracks.map((track) => track.readyState)).toEqual(["ended", "ended"]);
    expect(seen.open, "no context left").toBe(0);
  });
});
