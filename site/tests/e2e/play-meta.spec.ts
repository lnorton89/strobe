import { readFileSync } from "node:fs";
import path from "node:path";
import { expect, test, type Page } from "@playwright/test";

/*
 * The app's meta controls in the sandbox (D841, backlog W-01): the Meta panel
 * runs the picture through the app's own post stage, a preset carries the meta
 * channel, a script reaches the bank by `meta/`, and a preset's media channel
 * shows a picture the visitor added behind syn_Media. strobe-web's native
 * tests hold the pictures byte for byte to the app's; these hold the page to
 * the engine.
 *
 * Chromium is asked for SwiftShader, as in play.spec.ts: a CI runner has no
 * GPU.
 */

test.use({
  launchOptions: {
    args: ["--use-angle=swiftshader", "--enable-unsafe-swiftshader"],
    ...(process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE
      ? { executablePath: process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE }
      : {}),
  },
});

type StoredScene = { title: string; files: Record<string, string>; images?: Record<string, string> };

const OWN = path.resolve(__dirname, "../../../crates/strobe-web/tests/fixtures");

async function openStored(page: Page, scene: StoredScene) {
  await page.addInitScript((stored) => {
    window.localStorage.setItem("strobe.play.scene", stored);
  }, JSON.stringify(scene));
  await page.goto("/play/");
  await expect(page.getByText(/^Compiled · /)).toBeVisible({ timeout: 30_000 });
}

/** The canvas's colour at its centre, as 0..255 RGB. */
function centre(page: Page) {
  return page.evaluate(() => {
    const canvas = document.querySelector<HTMLCanvasElement>("section[aria-label=Preview] canvas");
    if (!canvas) return [0, 0, 0];
    const copy = document.createElement("canvas");
    copy.width = canvas.width;
    copy.height = canvas.height;
    const context = copy.getContext("2d");
    if (!context) return [0, 0, 0];
    context.drawImage(canvas, 0, 0);
    const data = context.getImageData(Math.floor(canvas.width / 2), Math.floor(canvas.height / 2), 1, 1).data;
    return Array.from(data.slice(0, 3));
  });
}

/** Whether a colour is within two levels of `want` in every channel. */
const near = (seen: number[], want: number[]) =>
  seen.length === want.length && seen.every((value, i) => Math.abs(value - (want[i] ?? 0)) <= 2);

const SOLID = "vec4 renderMain() {\n    return vec4(0.2, 0.4, 0.6, 1.0);\n}\n";
const PLAIN = [51, 102, 153];
const INVERTED = [204, 153, 102];

test("the Meta panel inverts the picture and a preset brings it back", async ({ page }) => {
  await openStored(page, { title: "meta", files: { "main.glsl": SOLID } });
  await expect.poll(async () => near(await centre(page), PLAIN), { timeout: 15_000 }).toBe(true);

  await page.getByText("Meta", { exact: true }).click();
  const meta = page.getByTestId("play-meta");
  const invert = meta.getByRole("switch", { name: "invert" });
  await invert.click();
  await expect(invert).toHaveAttribute("aria-checked", "true");
  await expect.poll(async () => near(await centre(page), INVERTED), { timeout: 15_000 }).toBe(true);

  page.once("dialog", (dialog) => void dialog.accept("negative"));
  await page.getByRole("button", { name: "Save preset" }).click();
  await page.getByRole("tab", { name: "presets/negative.json" }).click();
  await expect(page.locator(".cm-content")).toContainText('"invert": 1');

  await invert.click();
  await expect.poll(async () => near(await centre(page), PLAIN), { timeout: 15_000 }).toBe(true);
  await page.locator("#play-preset").selectOption("presets/negative.json");
  await expect(page.getByText("Applied preset negative")).toBeVisible();
  await expect(invert).toHaveAttribute("aria-checked", "true");
  await expect.poll(async () => near(await centre(page), INVERTED), { timeout: 15_000 }).toBe(true);
});

test("a script reaches the meta controls by meta/", async ({ page }) => {
  await openStored(page, {
    title: "meta script",
    files: {
      "main.glsl": SOLID,
      "script.js": 'function update() {\n  setControl("meta/Invert", 1);\n}\n',
    },
  });
  await expect.poll(async () => near(await centre(page), INVERTED), { timeout: 15_000 }).toBe(true);
  await page.getByText("Meta", { exact: true }).click();
  await expect(page.getByTestId("play-meta").getByRole("switch", { name: "invert" })).toHaveAttribute(
    "aria-checked",
    "true",
    { timeout: 5_000 },
  );
  await expect(page.getByText(/^script\.js:/)).toHaveCount(0);
});

test("a preset's media channel shows the picture added behind syn_Media", async ({ page }) => {
  const still = readFileSync(path.join(OWN, "media-still.synScene/still.png")).toString("base64");
  await openStored(page, {
    title: "media preset",
    files: {
      // No MEDIA of its own: the preset's picture is the operator's choice.
      "main.glsl":
        "vec4 renderMain() {\n    return vec4(texture(syn_Media, _uv).rgb * 0.8 + 0.2 * syn_MediaType, 1.0);\n}\n",
      "presets/lit.json": JSON.stringify({
        name: "lit",
        meta_format: 2,
        channels: { scene: true, meta: true, media: true },
        scene: {},
        meta: {},
        media: "still.png",
      }),
    },
    images: { "still.png": still },
  });
  expect(await centre(page)).toEqual([0, 0, 0]);
  await page.locator("#play-preset").selectOption("presets/lit.json");
  await expect(page.getByText("Applied preset lit")).toBeVisible();
  await expect
    .poll(async () => (await centre(page)).reduce((sum, value) => sum + value, 0), { timeout: 15_000 })
    .toBeGreaterThan(0);
});
