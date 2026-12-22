import { expect, test, type Page } from "./policy";

/*
 * What the visitor did stays theirs (W-06): a reload brings back the scene
 * they changed, however they changed it and whatever address it came from; a
 * scene opened after another starts at its own values; From image stops when
 * it is closed; and live audio reaches the picture, from the source chosen
 * last, under the page's own content policy (the built page carries it, so
 * only a test on the built page can say so).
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

/** A second of a 440 Hz tone, as a mono 16-bit WAV. */
function toneWav(): Buffer {
  const rate = 8000;
  const wav = Buffer.alloc(44 + rate * 2);
  wav.write("RIFF", 0);
  wav.writeUInt32LE(36 + rate * 2, 4);
  wav.write("WAVEfmt ", 8);
  wav.writeUInt32LE(16, 16);
  wav.writeUInt16LE(1, 20);
  wav.writeUInt16LE(1, 22);
  wav.writeUInt32LE(rate, 24);
  wav.writeUInt32LE(rate * 2, 28);
  wav.writeUInt16LE(2, 32);
  wav.writeUInt16LE(16, 34);
  wav.write("data", 36);
  wav.writeUInt32LE(rate * 2, 40);
  for (let i = 0; i < rate; i += 1) {
    wav.writeInt16LE(Math.round(20_000 * Math.sin((2 * Math.PI * 440 * i) / rate)), 44 + i * 2);
  }
  return wav;
}

const ID = "abcdefghjk";
const compiled = (page: Page) => page.getByText(/^Compiled · /);

const levelScene = (title: string) => ({
  title,
  files: {
    "main.glsl": `// ${title}\nvec4 renderMain() { return vec4(level, 0.2, 0.2, 1.0); }\n`,
    "scene.json": `{"CONTROLS":[{"NAME":"level","TYPE":"slider","MIN":0,"MAX":1,"DEFAULT":0.5}]}`,
  },
});

async function serveSharedLink(page: Page) {
  await page.route(`**/s/${ID}`, async (route) => {
    const response = await route.fetch({ url: new URL("/play/", route.request().url()).toString() });
    await route.fulfill({ response });
  });
  await page.route(`**/api/scene/${ID}`, (route) => route.fulfill({ json: levelScene("friend") }));
}

test("a library scene edited here is still edited after a reload", async ({ page }) => {
  await page.goto("/play/?scene=02-plasma-pulse");
  await expect(compiled(page)).toBeVisible({ timeout: 60_000 });
  await page.locator(".cm-content").click();
  await page.keyboard.press("ControlOrMeta+Home");
  await page.keyboard.insertText("// my edit\n");
  await expect
    .poll(() => page.evaluate(() => window.localStorage.getItem("strobe.play.scene") ?? ""))
    .toContain("my edit");
  await page.reload();
  await expect(compiled(page)).toBeVisible({ timeout: 60_000 });
  await expect(page.locator(".cm-content")).toContainText("// my edit");
});

test("a preset saved in a shared scene is there after a reload", async ({ page }) => {
  await serveSharedLink(page);
  await page.goto(`/s/${ID}`);
  await expect(compiled(page)).toBeVisible({ timeout: 60_000 });
  page.once("dialog", (dialog) => void dialog.accept("mine"));
  await page.getByRole("button", { name: "Save preset" }).click();
  await expect(page.getByRole("tab", { name: "presets/mine.json" })).toBeVisible();
  await page.reload();
  await expect(compiled(page)).toBeVisible({ timeout: 60_000 });
  await expect(page.getByRole("tab", { name: "presets/mine.json" })).toBeVisible();
});

test("an edit made while Share uploads is not swapped for the shared copy", async ({ page }) => {
  await serveSharedLink(page);
  let answer: () => void = () => undefined;
  const asked = new Promise<void>((resolve) => {
    void page.route("**/api/share", async (route) => {
      resolve();
      await new Promise<void>((go) => {
        answer = go;
      });
      await route.fulfill({
        status: 201,
        json: { id: ID, url: new URL(`/s/${ID}`, route.request().url()).toString() },
      });
    });
  });
  await page.goto("/play/");
  await expect(compiled(page)).toBeVisible({ timeout: 60_000 });
  await page.getByRole("button", { name: "Share", exact: true }).click();
  await asked;
  await page.locator(".cm-content").click();
  await page.keyboard.insertText("// late edit\n");
  answer();
  await expect(page.getByRole("textbox", { name: "Share link" })).toHaveValue(new RegExp(`/s/${ID}$`));
  expect(new URL(page.url()).pathname, "the page is not the shared scene").toBe("/play/");
});

test("a scene opened after another starts at its own control values", async ({ page }) => {
  await page.route("**/generated/play/02-plasma-pulse.json", (route) =>
    route.fulfill({ json: levelScene("second") }),
  );
  await page.addInitScript((stored) => {
    window.localStorage.setItem("strobe.play.scene", stored);
  }, JSON.stringify(levelScene("first")));
  await page.goto("/play/");
  await expect(compiled(page)).toBeVisible({ timeout: 60_000 });
  const slider = page.locator("section[aria-label=Preview] input[type=range]").first();
  await slider.fill("1");
  await expect(slider).toHaveValue("1");
  await page.locator("#play-scene").selectOption("02-plasma-pulse");
  await expect(page.locator("#play-title")).toHaveValue("second");
  await expect(slider).toHaveValue("0.5", { timeout: 15_000 });
});

test("closing From image stops the model, and what it was writing never opens", async ({ page }) => {
  let answer: () => void = () => undefined;
  let asks = 0;
  const cors = { "Access-Control-Allow-Origin": "*" };
  await page.route("https://openrouter.ai/**", async (route) => {
    if (route.request().url().includes("/models")) {
      await route.fulfill({
        json: { data: [{ id: "test/vision", architecture: { input_modalities: ["image", "text"] } }] },
        headers: cors,
      });
      return;
    }
    asks += 1;
    await new Promise<void>((go) => {
      answer = go;
    });
    const content =
      "<scene_json>{ \"TITLE\": \"The model's\" }</scene_json><main_glsl>vec4 renderMain() { return vec4(_uv, 0.5 + 0.5 * sin(TIME), 1.0); }</main_glsl>";
    await route.fulfill({ json: { choices: [{ message: { content } }] }, headers: cors }).catch(() => undefined);
  });
  await page.goto("/play/");
  await expect(compiled(page)).toBeVisible({ timeout: 60_000 });
  await page.getByRole("button", { name: "From image" }).click();
  const dialog = page.getByRole("dialog", { name: "Make a scene from a picture" });
  const png = await page.evaluate(() => {
    const canvas = document.createElement("canvas");
    canvas.width = canvas.height = 64;
    const context = canvas.getContext("2d");
    if (context) {
      context.fillStyle = "#d04020";
      context.fillRect(8, 8, 40, 40);
    }
    return canvas.toDataURL("image/png").split(",")[1] ?? "";
  });
  await page.getByTestId("from-image-file").setInputFiles({
    name: "p.png",
    mimeType: "image/png",
    buffer: Buffer.from(png, "base64"),
  });
  await dialog.getByText("Use your own AI model").click();
  await dialog.getByLabel("API key").fill("test-key-123");
  await dialog.getByRole("button", { name: "Load models" }).click();
  await expect(dialog.getByLabel("Model")).toHaveValue("test/vision");
  await dialog.getByRole("button", { name: /write/i }).click();
  await expect.poll(() => asks).toBe(1);

  await dialog.getByRole("button", { name: "Close" }).click();
  await expect(dialog).toBeHidden();
  await page.locator(".cm-content").click();
  await page.keyboard.insertText("// back to my own\n");
  answer();
  await page.waitForTimeout(4000);
  await expect(page.locator(".cm-content")).toContainText("// back to my own");
  expect(asks, "nothing more was asked for").toBe(1);
});

test("a microphone allowed after another choice was made is closed", async ({ page }) => {
  await page.addInitScript(() => {
    const spy = window as unknown as { tracks: MediaStreamTrack[]; allow: (() => void)[] };
    spy.tracks = [];
    spy.allow = [];
    navigator.mediaDevices.getUserMedia = async () => {
      await new Promise<void>((resolve) => spy.allow.push(resolve));
      const { stream } = new AudioContext().createMediaStreamDestination();
      spy.tracks.push(...stream.getTracks());
      return stream;
    };
  });
  await page.goto("/play/");
  await expect(compiled(page)).toBeVisible({ timeout: 60_000 });
  const audio = page.locator("#play-audio");
  await audio.selectOption("mic");
  await audio.selectOption("silent");
  await expect(audio).toHaveValue("silent");
  await page.evaluate(() => {
    for (const allow of (window as unknown as { allow: (() => void)[] }).allow) allow();
  });
  await expect
    .poll(() =>
      page.evaluate(() => (window as unknown as { tracks: MediaStreamTrack[] }).tracks.map((track) => track.readyState)),
    )
    .toEqual(["ended"]);
  await expect(audio, "the later choice stands").toHaveValue("silent");
});

test("an audio file drives the picture", async ({ page }) => {
  await page.addInitScript(
    (stored) => {
      window.localStorage.setItem("strobe.play.scene", stored);
    },
    JSON.stringify({
      title: "heard",
      files: { "main.glsl": "vec4 renderMain() { return vec4(step(0.02, syn_Level), 0.0, 0.0, 1.0); }\n" },
    }),
  );
  await page.goto("/play/");
  await expect(compiled(page)).toBeVisible({ timeout: 60_000 });
  const red = () =>
    page.evaluate(() => {
      const canvas = document.querySelector<HTMLCanvasElement>("section[aria-label=Preview] canvas");
      const copy = document.createElement("canvas");
      copy.width = copy.height = 1;
      const context = copy.getContext("2d");
      if (!canvas || !context) return -1;
      context.drawImage(canvas, 0, 0, 1, 1);
      return context.getImageData(0, 0, 1, 1).data[0] ?? -1;
    });
  await page.locator("#play-audio").selectOption("silent");
  await expect.poll(red, "silence is dark").toBe(0);
  await page.locator("#play-audio-file").setInputFiles({
    name: "tone.wav",
    mimeType: "audio/wav",
    buffer: toneWav(),
  });
  await expect(page.locator("#play-audio"), "the file is the source").toHaveValue("file");
  await expect.poll(red, { message: "the tone lights it", timeout: 15_000 }).toBeGreaterThan(200);
});
