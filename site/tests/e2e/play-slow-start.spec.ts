import { expect, test } from "./policy";

/*
 * What /play says when what it needs to start does not arrive (D1344): a
 * download that hangs, one that fails, and a scene that never comes.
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

const WASM = "**/generated/engine/*/strobe_web_bg.wasm";

test("an engine that hangs says so, and still starts when it arrives", async ({ page }) => {
  let arrive = () => {};
  const held = new Promise<void>((resolve) => {
    arrive = resolve;
  });
  await page.route(WASM, async (route) => {
    await held;
    await route.continue();
  });
  await page.goto("/play/");
  await expect(page.getByText("Starting the engine…")).toBeVisible();
  await expect(page.getByText(/^Still downloading the engine/)).toBeVisible({ timeout: 30_000 });
  arrive();
  await expect(page.getByText(/^Compiled · /)).toBeVisible({ timeout: 60_000 });
});

test("an engine that fails to arrive offers a reload, which starts it", async ({ page }) => {
  await page.route(WASM, (route) => route.abort(), { times: 1 });
  await page.goto("/play/");
  await expect(page.getByText("The sandbox could not start")).toBeVisible({ timeout: 30_000 });
  await page.getByRole("button", { name: "Reload" }).click();
  await expect(page.getByText(/^Compiled · /)).toBeVisible({ timeout: 60_000 });
});

test("a scene that never arrives does not hold the page", async ({ page }) => {
  await page.route("**/generated/play/*.json", () => {});
  await page.goto("/play/?scene=never");
  await expect(page.getByText(/took too long to arrive/)).toBeVisible({ timeout: 60_000 });
  await expect(page.getByText(/^Compiled · /)).toBeVisible({ timeout: 60_000 });
});
