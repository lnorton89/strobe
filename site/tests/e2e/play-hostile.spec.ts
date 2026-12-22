import { expect, hostPolicy, test, type Page } from "./policy";

/*
 * Hostile and broken input to /play (W-08, W-10): a script that reaches for
 * the network, one that never returns, a stored scene that is not JSON, a
 * refused microphone, a browser without WebGL2, and the site's content
 * policy applied to the page as the host would send it. Each fails when the
 * guard it tests is taken out.
 *
 * Chromium is asked for SwiftShader, as in play.spec.ts.
 */

test.use({
  launchOptions: {
    args: ["--use-angle=swiftshader", "--enable-unsafe-swiftshader"],
    ...(process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE
      ? { executablePath: process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE }
      : {}),
  },
});

test.setTimeout(120_000);

const BARS = `vec4 renderMain() {
    float w = sin(_uv.x * 12.0 + TIME * 2.0);
    return vec4(vec3(0.5 + 0.5 * w), 1.0);
}
`;
const compiled = (page: Page) => page.getByText(/^Compiled · /);

async function seedRaw(page: Page, text: string) {
  await page.addInitScript((value) => {
    if (window.sessionStorage.getItem("seeded")) return;
    window.sessionStorage.setItem("seeded", "1");
    window.localStorage.setItem("strobe.play.scene", value);
  }, text);
}
const seed = (page: Page, files: Record<string, string>) =>
  seedRaw(page, JSON.stringify({ title: "hostile", files }));

test("a shared scene's script has no network: nothing leaves the page", async ({ page, context }) => {
  const sent: string[] = [];
  context.on("request", (request) => {
    if (/\/api\//.test(request.url())) sent.push(`${request.method()} ${request.url()}`);
  });
  await seed(page, {
    "main.glsl": BARS,
    "script.js": `
      var seen = [typeof fetch, typeof XMLHttpRequest, typeof WebSocket, typeof importScripts, typeof indexedDB].join(",");
      console.log("reach=" + seen);
      try { fetch("/api/share", { method: "POST", body: "{}" }); } catch (e) { console.log("fetch refused"); }
      try { new XMLHttpRequest(); } catch (e) { console.log("xhr refused"); }
      function update() {}
    `,
  });
  await page.goto("/play/");
  await expect(page.getByText("reach=undefined,undefined,undefined,undefined,undefined")).toBeVisible();
  await expect(page.getByText("fetch refused")).toBeVisible();
  await page.waitForTimeout(500);
  expect(sent, "no request reached the site's API").toEqual([]);
});

/** A script that posts to the page itself, as a hostile shared scene's can. */
const POSTS = {
  "text that is not text": `
    function update() { if (FRAMECOUNT > 5) self.postMessage({ type: "frame", uniforms: [], writes: [], console: [{ level: "log", text: { nested: 1 } }] }); }`,
  "lines and an error of its own shape": `
    self.postMessage({ type: "loaded", uniforms: [["ok", 1]], console: [{ level: "log", text: { nested: 1 } }], error: { nested: 1 } });
    function update() {}`,
  "things that are no message at all": `
    function update() { if (FRAMECOUNT <= 5) return; self.postMessage(null); self.postMessage({ type: "frame" }); self.postMessage({ type: "frame", uniforms: "x", writes: 7, console: {} }); }`,
  "writes the engine never expects": `
    function update() { if (FRAMECOUNT > 5) self.postMessage({ type: "frame", uniforms: [NaN], console: [], writes: [{ op: "set", name: {}, values: "x" }, null, { op: "format", name: "a" }] }); }`,
  "a flood": `
    function update() { while (FRAMECOUNT > 5) self.postMessage({ type: "frame", uniforms: [], writes: [], console: [{ level: "log", text: "flood" }] }); }`,
};

for (const [what, script] of Object.entries(POSTS)) {
  test(`a script that posts ${what} is stopped, and the page and picture go on`, async ({ page }) => {
    const errors: string[] = [];
    page.on("pageerror", (error) => errors.push(String(error)));
    await seed(page, { "main.glsl": BARS, "script.js": script });
    await page.goto("/play/");
    await expect(page.getByText(/the script is stopped/)).toBeVisible({ timeout: 30_000 });
    await expect(page.getByText(/^[1-9]\d* fps$/), "the picture still draws").toBeVisible({ timeout: 30_000 });
    // The page still answers: the scene can be opened, and named.
    await page.locator("#play-title").fill("mine now");
    await expect(page.locator("#play-title")).toHaveValue("mine now");
    expect(errors, "nothing was thrown").toEqual([]);
  });
}

test("a script that never returns is stopped and the page stays usable", async ({ page }) => {
  await seed(page, { "main.glsl": BARS, "script.js": "while (true) {}" });
  await page.goto("/play/");
  await expect(page.getByText(/setup\(\) did not return/)).toBeVisible({ timeout: 30_000 });
  await expect(page.locator(".cm-content")).toBeVisible();
  // The scene itself still compiled and draws: the status line gives way to the error.
  await expect(page.getByText(/^[1-9]\d* fps$/)).toBeVisible({ timeout: 30_000 });
});

test("a script's load error stays on the status line while frames run", async ({ page }) => {
  await seed(page, { "main.glsl": BARS, "script.js": 'throw new Error("boom at load"); function update() {}' });
  await page.goto("/play/");
  const error = page.getByText(/boom at load/);
  await expect(error).toBeVisible({ timeout: 60_000 });
  await expect(page.getByText(/^[1-9]\d* fps$/)).toBeVisible({ timeout: 30_000 });
  await page.waitForTimeout(1500);
  await expect(error, "frames did not wipe it").toBeVisible();
  await expect(page.getByText(/^Compiled · /)).toHaveCount(0);
});

test("a stored scene that is not JSON opens the blank scene", async ({ page }) => {
  await seedRaw(page, "{ this is not json");
  await page.goto("/play/");
  await expect(compiled(page)).toBeVisible({ timeout: 60_000 });
  await expect(page.locator(".cm-content")).toContainText("renderMain");
});

test("a refused microphone is a notice and the sandbox keeps running", async ({ page }) => {
  await page.addInitScript(() => {
    Object.defineProperty(navigator, "mediaDevices", {
      value: { getUserMedia: () => Promise.reject(new DOMException("Permission denied", "NotAllowedError")) },
    });
  });
  await page.goto("/play/");
  await expect(compiled(page)).toBeVisible({ timeout: 60_000 });
  await page.locator("#play-audio").selectOption("mic");
  await expect(page.getByText(/^Audio: NotAllowedError/)).toBeVisible();
  await expect(page.getByText(/^[1-9]\d* fps$/)).toBeVisible({ timeout: 15_000 });
});

test("a browser without WebGL2 is told what the sandbox needs", async ({ page }) => {
  await page.addInitScript(() => {
    const real = HTMLCanvasElement.prototype.getContext;
    HTMLCanvasElement.prototype.getContext = function (this: HTMLCanvasElement, type: string, ...rest: unknown[]) {
      if (type === "webgl2") return null;
      return (real as (...args: unknown[]) => unknown).call(this, type, ...rest);
    } as typeof real;
  });
  await page.goto("/play/");
  await expect(page.getByRole("heading", { name: "The sandbox could not start" })).toBeVisible({ timeout: 30_000 });
  await expect(page.getByText(/WebGL2/).first()).toBeVisible();
});

test.describe("the content policy", () => {
  // The injected script below is meant to be blocked.
  test.use({ allowedViolations: [/^script-src-elem inline/] });

  test("every page names its own scripts, and the script host has a policy of its own", async ({ page }) => {
    expect(hostPolicy(), "the header file gives the host a policy").toContain("connect-src 'none'");
    await page.goto("/play/");
    const meta = await page.locator('meta[http-equiv="Content-Security-Policy"]').getAttribute("content");
    expect(meta, "the page names its own scripts").toMatch(/^script-src 'self' 'wasm-unsafe-eval' 'sha256-/);
    expect(meta, "and allows no blanket inline script").not.toMatch(/script-src[^;]*unsafe-inline/);
    expect(meta, "or eval").not.toMatch(/script-src[^;]*[^-]unsafe-eval/);
  });

  test("the sandbox and a scripted scene work under it, and an injected inline script does not run", async ({ page, context, violations }) => {
    const sent: string[] = [];
    context.on("request", (request) => {
      if (/\/api\//.test(request.url())) sent.push(request.url());
    });
    await seed(page, {
      "main.glsl": BARS,
      "script.js": 'console.log("ran " + (1 + 1)); try { fetch("/api/share"); } catch (e) {} function update() {}',
    });
    await page.goto("/play/");
    await expect(page.getByText("ran 2")).toBeVisible({ timeout: 60_000 });
    await expect(compiled(page)).toBeVisible({ timeout: 30_000 });
    const ran = await page.evaluate(() => {
      const script = document.createElement("script");
      script.textContent = "window.__injected = 1";
      document.head.append(script);
      return (window as unknown as { __injected?: number }).__injected ?? 0;
    });
    expect(ran, "an inline script nobody hashed does not run").toBe(0);
    // The fixture fails the test on any other violation.
    await expect.poll(() => violations.join("\n"), "and the page says it was blocked").toContain("inline");
    expect(sent, "the script reached nothing").toEqual([]);
  });
});
