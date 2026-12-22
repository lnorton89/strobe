import type { Page } from "./policy";
import { expect, test } from "./policy";

/*
 * Everything /play loads or asks for at run time, run once under the built
 * page's own content policy (D1169). The policy fixture fails a test on any
 * violation; each test also says the thing worked, since a blocked load is
 * usually caught and turned into a message or a fallback. Nothing leaves the
 * machine: every provider and every route of the Worker is answered here.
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

const compiled = (page: Page) => page.getByText(/^Compiled · /);
const CORS = { "Access-Control-Allow-Origin": "*", "Access-Control-Allow-Headers": "*" };
const READING = '{"layout":"radial","motif":"fire","mood":"wild","subject":"wheel"}';

/* ---- a model small enough to write here ----------------------------------- */

const varint = (n: number): number[] => (n < 128 ? [n] : [(n & 127) | 128, ...varint(n >>> 7)]);
const int = (field: number, n: number) => [...varint(field << 3), ...varint(n)];
const bytes = (field: number, body: number[]) => [...varint((field << 3) | 2), ...varint(body.length), ...body];
const text = (field: number, s: string) => bytes(field, [...Buffer.from(s, "utf8")]);

/**
 * An ONNX model with CLIP's vision half's input and output and nothing inside
 * but an average: the real one is 89 MB, and what is under test is that the
 * page may fetch, compile and run it.
 */
function tinyVisionModel(): Buffer {
  const tensor = (name: string, dims: number) => {
    const shape = Array.from({ length: dims }, (_, i) => bytes(1, text(2, `${name}${i}`))).flat();
    return [...text(1, name), ...bytes(2, bytes(1, [...int(1, 1), ...bytes(2, shape)]))];
  };
  const node = (input: string, output: string, op: string) =>
    bytes(1, [...text(1, input), ...text(2, output), ...text(4, op)]);
  const graph = [
    ...node("pixel_values", "pooled", "GlobalAveragePool"),
    ...node("pooled", "image_embeds", "Flatten"),
    ...text(2, "tiny"),
    ...bytes(11, tensor("pixel_values", 4)),
    ...bytes(12, tensor("image_embeds", 2)),
  ];
  return Buffer.from([...int(1, 8), ...bytes(7, graph), ...bytes(8, [...text(1, ""), ...int(2, 17)])]);
}

/** Opens From image with a picture in it. */
async function openFromImage(page: Page, base: string) {
  await page.goto(`${base}/play/`);
  await expect(compiled(page)).toBeVisible({ timeout: 60_000 });
  await page.getByRole("button", { name: "From image" }).click();
  const dialog = page.getByRole("dialog", { name: "Make a scene from a picture" });
  const png = await page.evaluate(() => {
    const canvas = document.createElement("canvas");
    canvas.width = canvas.height = 96;
    const context = canvas.getContext("2d");
    if (context) {
      context.fillStyle = "#103060";
      context.fillRect(0, 0, 96, 96);
      context.fillStyle = "#e08020";
      context.fillRect(20, 20, 40, 40);
    }
    return canvas.toDataURL("image/png").split(",")[1] ?? "";
  });
  await page.getByTestId("from-image-file").setInputFiles({
    name: "p.png",
    mimeType: "image/png",
    buffer: Buffer.from(png, "base64"),
  });
  await expect(dialog.getByText("Read it for me")).toBeVisible();
  return dialog;
}

test("the in-browser model is fetched from this site, compiled and run", async ({ page, baseURL }) => {
  const files: Record<string, string | Buffer> = {
    "config.json": JSON.stringify({ model_type: "clip", architectures: ["CLIPVisionModelWithProjection"] }),
    "preprocessor_config.json": JSON.stringify({
      image_processor_type: "CLIPImageProcessor",
      do_resize: true,
      size: 224,
      do_center_crop: true,
      crop_size: 224,
      do_rescale: true,
      do_normalize: true,
      do_convert_rgb: true,
      image_mean: [0.5, 0.5, 0.5],
      image_std: [0.5, 0.5, 0.5],
      resample: 3,
    }),
    "onnx/vision_model_quantized.onnx": tinyVisionModel(),
  };
  const asked: string[] = [];
  await page.route("**/api/models/**", (route) => {
    const name = new URL(route.request().url()).pathname.replace(/^.*clip-vit-base-patch32\//, "");
    asked.push(name);
    const body = files[name];
    return body === undefined
      ? route.fulfill({ status: 404 })
      : route.fulfill({ body, contentType: name.endsWith(".json") ? "application/json" : "application/octet-stream" });
  });
  const elsewhere: string[] = [];
  page.on("request", (request) => {
    if (/huggingface|jsdelivr/.test(request.url())) elsewhere.push(request.url());
  });
  const dialog = await openFromImage(page, baseURL ?? "");
  await dialog.getByRole("button", { name: /^In this browser/ }).click();
  await expect(dialog.getByText("Read in your browser. Change anything that looks wrong.")).toBeVisible({
    timeout: 60_000,
  });
  expect(asked, "the weights came from this site").toContain("onnx/vision_model_quantized.onnx");
  expect(elsewhere, "and nothing from another").toEqual([]);
});

test("the free service reads a picture", async ({ page, baseURL }) => {
  await page.route("**/api/read-image", (route) => route.fulfill({ json: { reading: JSON.parse(READING) } }));
  const dialog = await openFromImage(page, baseURL ?? "");
  await dialog.getByRole("button", { name: /^Free service/ }).click();
  await expect(dialog.getByText(/Read by the free service/)).toBeVisible();
  await expect(dialog.getByRole("button", { name: "fire" })).toHaveAttribute("aria-pressed", "true");
});

/** What each provider answers: its list of models, and a reply's text in its own shape. */
const PROVIDERS = [
  {
    id: "openrouter",
    host: "https://openrouter.ai/**",
    models: { data: [{ id: "test/vision", architecture: { input_modalities: ["image"] } }] },
    reply: (content: string) => ({ choices: [{ message: { content } }] }),
  },
  {
    id: "anthropic",
    host: "https://api.anthropic.com/**",
    models: { data: [{ id: "claude-test" }] },
    reply: (content: string) => ({ content: [{ type: "text", text: content }] }),
  },
  {
    id: "openai",
    host: "https://api.openai.com/**",
    models: { data: [{ id: "gpt-test" }] },
    reply: (content: string) => ({ choices: [{ message: { content } }] }),
  },
  {
    id: "google",
    host: "https://generativelanguage.googleapis.com/**",
    models: { models: [{ name: "models/gemini-test", supportedGenerationMethods: ["generateContent"] }] },
    reply: (content: string) => ({ candidates: [{ content: { parts: [{ text: content }] } }] }),
  },
];

for (const provider of PROVIDERS) {
  test(`${provider.id} lists its models, reads the picture and writes a scene`, async ({ page, baseURL }) => {
    const scene =
      '<scene_json>{ "TITLE": "Written" }</scene_json><main_glsl>vec4 renderMain() { return vec4(_uv, 0.5 + 0.5 * sin(TIME), 1.0); }</main_glsl>';
    await page.route(provider.host, (route) => {
      const request = route.request();
      if (request.method() === "OPTIONS") return route.fulfill({ status: 204, headers: CORS });
      if (request.method() === "GET") return route.fulfill({ json: provider.models, headers: CORS });
      const wants = request.postData()?.includes("You read pictures") ? READING : scene;
      return route.fulfill({ json: provider.reply(wants), headers: CORS });
    });
    const dialog = await openFromImage(page, baseURL ?? "");
    await dialog.getByText("Use your own AI model").click();
    await dialog.getByLabel("Provider").selectOption(provider.id);
    await dialog.getByLabel("API key").fill("not-a-real-key");
    await dialog.getByRole("button", { name: "Load models" }).click();
    await expect(dialog.getByText("1 models take pictures.")).toBeVisible();
    await dialog.getByRole("button", { name: "Read the picture" }).click();
    await expect(dialog.getByText(/^Read by your model/)).toBeVisible();
    await dialog.getByLabel("Critique rounds").selectOption("0");
    await dialog.getByRole("button", { name: "Write a scene" }).click();
    await expect(dialog).toBeHidden({ timeout: 60_000 });
    await expect(page.locator("#play-title")).toHaveValue("Written");
    await expect(compiled(page)).toBeVisible();
  });
}

test("OpenRouter's sign-in comes back with a key", async ({ page }) => {
  await page.addInitScript(() => sessionStorage.setItem("strobe.play.openrouter-verifier", "v"));
  await page.route("https://openrouter.ai/**", (route) =>
    route.request().method() === "OPTIONS"
      ? route.fulfill({ status: 204, headers: CORS })
      : route.fulfill({ json: { key: "not-a-real-key" }, headers: CORS }),
  );
  await page.goto("/play/?code=abc");
  await expect(page.getByText("Signed in to OpenRouter. Choose your picture.")).toBeVisible({ timeout: 60_000 });
});

test("a scene with a script and a picture is shared, exported and opened again", async ({ page }) => {
  const png = Buffer.from(
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC",
    "base64",
  );
  await page.addInitScript(
    (stored) => window.localStorage.setItem("strobe.play.scene", stored),
    JSON.stringify({
      title: "whole",
      files: {
        "main.glsl": "vec4 renderMain() { return vec4(texture(dot1, _uv).rgb * pulse, 1.0); }\n",
        "scene.json": '{ "IMAGES": [ { "NAME": "dot1", "PATH": "dot.png" } ] }',
        "script.js": 'function update() { setUniform("pulse", 1.0); }\n',
      },
      images: { "dot.png": png.toString("base64") },
    }),
  );
  let shared: { card?: string } = {};
  await page.route("**/api/share", (route) => {
    shared = route.request().postDataJSON() as typeof shared;
    return route.fulfill({
      status: 201,
      json: { id: "abcdefghjk", url: new URL("/s/abcdefghjk", route.request().url()).toString() },
    });
  });
  await page.goto("/play/");
  await expect(compiled(page)).toBeVisible({ timeout: 60_000 });
  await page.getByRole("tab", { name: "dot.png" }).click();
  await expect(page.getByRole("img", { name: /dot\.png/ }), "the picture is shown").toBeVisible();

  await page.getByRole("button", { name: "Share", exact: true }).click();
  await expect(page.getByRole("textbox", { name: "Share link" })).toHaveValue(/\/s\/abcdefghjk$/);
  expect(shared.card?.startsWith("/9j/"), "with a JPEG card").toBe(true);

  const download = page.waitForEvent("download");
  await page.getByRole("button", { name: "Export" }).click();
  const zip = await (await download).path();
  await page.locator("#play-scene").selectOption("-new");
  await expect(page.locator("#play-title")).toHaveValue("untitled");
  await page.locator('input[type=file][accept=".zip"]').setInputFiles(zip);
  await expect(page.locator("#play-title")).toHaveValue("whole");
  await expect(page.getByRole("tab", { name: "dot.png" })).toBeVisible();
  await expect(compiled(page)).toBeVisible();
});

test("a link that holds its scene opens without the Worker", async ({ page }) => {
  await page.route("**/api/share", (route) => route.fulfill({ status: 404, body: "" }));
  await page.goto("/play/");
  await expect(compiled(page)).toBeVisible({ timeout: 60_000 });
  await page.getByRole("button", { name: "Share", exact: true }).click();
  const link = page.getByRole("textbox", { name: "Share link" });
  await expect(link).toHaveValue(/#s=/);
  const url = await link.inputValue();
  await page.goto("about:blank");
  await page.goto(url);
  await expect(compiled(page)).toBeVisible({ timeout: 60_000 });
});
