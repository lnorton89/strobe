import { expect, test, type Page } from "./policy";

/*
 * Opening a shared link does not overwrite the visitor's own scene (W-06),
 * and a link cannot take the tab down (W-05). The Worker is not here, so
 * the /s/<id> page and its scene are answered by routes: the page is the
 * /play page, as the Worker serves it.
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

const MINE = `// mine
vec4 renderMain() { return vec4(0.1, 0.5, 0.9, 1.0); }
`;
const FRIEND = `// a friend's
vec4 renderMain() { return vec4(0.9, 0.2, 0.1, 1.0); }
`;
const ID = "abcdefghjk";

const compiled = (page: Page) => page.getByText(/^Compiled · /);
const stored = (page: Page) =>
  page.evaluate(() => window.localStorage.getItem("strobe.play.scene"));

/** The visitor's own scene, put where the page autosaves, once. */
async function seedMine(page: Page) {
  await page.addInitScript((text) => {
    if (window.sessionStorage.getItem("seeded")) return;
    window.sessionStorage.setItem("seeded", "1");
    window.localStorage.setItem("strobe.play.scene", text);
  }, JSON.stringify({ title: "mine", files: { "main.glsl": MINE } }));
}

async function serveSharedLink(page: Page) {
  await page.route(`**/s/${ID}`, async (route) => {
    const response = await route.fetch({ url: new URL("/play/", route.request().url()).toString() });
    await route.fulfill({ response });
  });
  await page.route(`**/api/scene/${ID}`, (route) =>
    route.fulfill({ json: { title: "friend", files: { "main.glsl": FRIEND } } }),
  );
}

test("a friend's link shows their scene and leaves the visitor's own in storage", async ({ page }) => {
  await seedMine(page);
  await serveSharedLink(page);
  await page.goto(`/s/${ID}`);
  await expect(compiled(page)).toBeVisible({ timeout: 60_000 });
  await expect(page.locator(".cm-content")).toContainText("a friend's");
  expect(JSON.parse((await stored(page)) ?? "{}").title, "still the visitor's").toBe("mine");

  // It says what this is, and it is the shared link that says it.
  await expect(page.getByTestId("play-visitor")).toContainText("Someone shared this scene");

  // Back on /play/ the visitor's own scene is there.
  await page.goto("/play/");
  await expect(compiled(page)).toBeVisible({ timeout: 60_000 });
  await expect(page.locator(".cm-content")).toContainText("// mine");
  await expect(page.locator("#play-title")).toHaveValue("mine");
  await expect(page.getByTestId("play-visitor")).toHaveCount(0);
});

test("the first edit of a shared scene is the visitor's own and is stored", async ({ page }) => {
  await seedMine(page);
  await serveSharedLink(page);
  await page.goto(`/s/${ID}`);
  await expect(compiled(page)).toBeVisible({ timeout: 60_000 });
  const editor = page.locator(".cm-content");
  await editor.click();
  await page.keyboard.press("ControlOrMeta+End");
  await page.keyboard.insertText("\n// edited");
  await expect.poll(async () => JSON.parse((await stored(page)) ?? "{}").title, { timeout: 10_000 }).toBe("friend");
});

test("a link that inflates to a hundred megabytes of zeros opens a blank scene, not a dead tab", async ({ page }) => {
  const { deflateRawSync } = await import("node:zlib");
  const bomb = deflateRawSync(Buffer.alloc(100 * 1024 * 1024))
    .toString("base64")
    .replaceAll("+", "-")
    .replaceAll("/", "_")
    .replace(/=+$/, "");
  await page.goto(`/play/#s=${bomb}`);
  await expect(compiled(page)).toBeVisible({ timeout: 60_000 });
  await expect(page.locator(".cm-content")).toContainText("renderMain");
});

test("on a phone a long scene does not push the rest of the page away", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto("/play/?scene=26-event-horizon");
  await expect(page.locator(".cm-content")).toContainText("Event Horizon", { timeout: 60_000 });
  const editor = await page.getByRole("region", { name: "Editor" }).boundingBox();
  expect(editor?.height ?? Infinity, "the editor scrolls inside itself").toBeLessThan(844);
});
