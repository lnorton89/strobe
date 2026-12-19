/*
 * Reading a request's body up to a limit, for every Worker route that takes
 * one (D527, W-09).
 */

/**
 * The request's body as bytes, or undefined once it passes `limit`. The
 * stream is read chunk by chunk and abandoned at the limit, so a body with
 * no Content-Length (or a false one) is never held whole.
 */
export async function readBounded(request: Request, limit: number): Promise<Uint8Array | undefined> {
  if (!request.body) return new Uint8Array();
  const reader = request.body.getReader();
  const chunks: Uint8Array[] = [];
  let total = 0;
  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    total += value.byteLength;
    if (total > limit) {
      await reader.cancel();
      return undefined;
    }
    chunks.push(value);
  }
  const all = new Uint8Array(total);
  let at = 0;
  for (const chunk of chunks) {
    all.set(chunk, at);
    at += chunk.byteLength;
  }
  return all;
}

