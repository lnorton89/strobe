/*
 * The /play page's audio tap (src/lib/play/audio.ts): mixes each block of
 * samples to mono and posts it to the page. It runs in the audio thread.
 */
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
