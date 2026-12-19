import { afterEach, describe, expect, it, vi } from "vitest";
import { NO_LIVE_AUDIO, openFile, openMicrophone } from "../../src/lib/play/audio";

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
