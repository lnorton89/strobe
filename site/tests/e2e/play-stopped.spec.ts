import { expect, test, type Page } from "@playwright/test";

/*
 * The sandbox says when the engine stopped and does not loop on a scene that
 * kills the GPU (W-07), and lowers its resolution when frames stay slow
 * (W-10). The engine is the real one; a throwing frame is made by adding a
 * line to its bindings as the page fetches them.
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
const CANVAS = "section[aria-label=Preview] canvas";
const compiled = (page: Page) => page.getByText(/^Compiled · /);

async function seed(page: Page, files: Record<string, string>, session: Record<string, string> = {}) {
  await page.addInitScript(
    ([stored, flags]) => {
      if (window.sessionStorage.getItem("seeded")) return;
      window.sessionStorage.setItem("seeded", "1");
      window.localStorage.setItem("strobe.play.scene", stored);
      for (const [key, value] of Object.entries(JSON.parse(flags) as Record<string, string>)) {
        window.sessionStorage.setItem(key, value);
      }
    },
    [JSON.stringify({ title: "kept", files }), JSON.stringify(session)] as const,
  );
}

function switchContext(page: Page, action: "lose" | "restore") {
  return page.evaluate(
    ([selector, what]) => {
      const holder = window as unknown as { contextSwitch?: WEBGL_lose_context };
      if (!holder.contextSwitch) {
        const canvas = document.querySelector<HTMLCanvasElement>(selector ?? "");
        holder.contextSwitch = canvas?.getContext("webgl2")?.getExtension("WEBGL_lose_context") ?? undefined;
      }
      if (what === "lose") holder.contextSwitch?.loseContext();
      else holder.contextSwitch?.restoreContext();
    },
    [CANVAS, action] as const,
  );
}

test("a frame that throws stops the loop and says so, with the scene kept", async ({ page }) => {
  await seed(page, { "main.glsl": BARS });
  await page.route("**/generated/engine/strobe_web.js", async (route) => {
    const response = await route.fetch();
    const body = await response.text();
    await route.fulfill({
      response,
      body: `${body}\nEngine.prototype.frame = function () { throw new Error("unreachable executed"); };\n`,
    });
  });
  await page.goto("/play/");
  const panel = page.getByTestId("play-engine-stopped");
  await expect(panel).toBeVisible({ timeout: 60_000 });
  await expect(panel).toContainText("The engine stopped");
  await expect(panel.getByRole("button", { name: "Reload" })).toBeVisible();
  const kept = await page.evaluate(() => window.localStorage.getItem("strobe.play.scene"));
  expect(kept, "the scene is still stored").toContain("0.5 + 0.5 * w");
});

test("scenes that make the browser take the context again and again are not run again by themselves", async ({ page }) => {
  await seed(page, { "main.glsl": BARS });
  await page.goto("/play/");
  await expect(compiled(page)).toBeVisible({ timeout: 60_000 });
  for (const round of [1, 2]) {
    await switchContext(page, "lose");
    await expect(page.getByTestId("play-context-lost"), `round ${round} waits`).toBeVisible();
    await switchContext(page, "restore");
    await expect(page.getByTestId("play-context-lost"), `round ${round} returns`).toHaveCount(0, { timeout: 30_000 });
  }
  const held = page.getByTestId("play-held");
  await expect(held, "the second loss within ten seconds holds the scene").toBeVisible();
  await expect(held).toContainText("graphics context");
  // Open blank: a blank scene runs, and the visitor's own is still stored.
  await held.getByRole("button", { name: "Open blank" }).click();
  await expect(held).toHaveCount(0);
  await expect(compiled(page)).toBeVisible({ timeout: 60_000 });
  const kept = await page.evaluate(() => window.localStorage.getItem("strobe.play.scene"));
  expect(kept, "stored scene untouched").toContain("0.5 + 0.5 * w");
});

test("after a compile that never came back, a reload does not run the scene by itself", async ({ page }) => {
  await seed(page, { "main.glsl": BARS }, { "strobe.play.compiling": "1" });
  await page.goto("/play/");
  const held = page.getByTestId("play-held");
  await expect(held).toBeVisible({ timeout: 60_000 });
  await expect(held).toContainText("did not finish");
  await expect(page.locator(".cm-content")).not.toContainText("0.5 + 0.5 * w");
  await held.getByRole("button", { name: "Run again" }).click();
  await expect(page.locator(".cm-content")).toContainText("0.5 + 0.5 * w");
  await expect(compiled(page)).toBeVisible({ timeout: 60_000 });
  await expect(held).toHaveCount(0);
  const flag = await page.evaluate(() => window.sessionStorage.getItem("strobe.play.compiling"));
  expect(flag, "the flag is cleared by a compile that finishes").toBeNull();
});

test("slow frames make the picture smaller", async ({ page }) => {
  // A clock that runs 50 ms a frame, whatever the machine does.
  await page.addInitScript(() => {
    let fake = 0;
    const real = window.requestAnimationFrame.bind(window);
    window.requestAnimationFrame = (callback) =>
      real(() => {
        fake += 50;
        callback(fake);
      });
  });
  await seed(page, { "main.glsl": BARS });
  await page.goto("/play/");
  await expect(compiled(page)).toBeVisible({ timeout: 60_000 });
  const widthNow = () => page.evaluate((selector) => document.querySelector<HTMLCanvasElement>(selector)?.width ?? 0, CANVAS);
  const full = await widthNow();
  expect(full, "it has a size").toBeGreaterThan(0);
  await expect.poll(widthNow, { timeout: 60_000 }).toBeLessThan(full * 0.8);
  await expect(page.getByText(/fewer pixels/)).toBeVisible();
});

test("the governor halves the pixels once, and frames that recover do not bring them back", async ({ page }) => {
  // W-10: the governor only goes down (see governor.ts: a flapping picture
  // would show every change as a jump), so "recovers" means the size holds.
  // The clock runs 50 ms a frame until the page's own canvas first shrinks,
  // and 16 ms a frame after that, decided inside the page so that no second
  // step down can sneak in between the test's reads.
  await page.addInitScript((selector) => {
    let fake = 0;
    let base = 0;
    let ms = 50;
    const real = window.requestAnimationFrame.bind(window);
    window.requestAnimationFrame = (callback) =>
      real(() => {
        const width = document.querySelector<HTMLCanvasElement>(selector)?.width ?? 0;
        if (width > 0 && width < base * 0.8) ms = 16;
        base = Math.max(base, width);
        fake += ms;
        callback(fake);
      });
  }, CANVAS);
  await seed(page, { "main.glsl": BARS });
  await page.goto("/play/");
  await expect(compiled(page)).toBeVisible({ timeout: 60_000 });
  const widthNow = () => page.evaluate((selector) => document.querySelector<HTMLCanvasElement>(selector)?.width ?? 0, CANVAS);
  const full = await widthNow();
  expect(full, "it has a size").toBeGreaterThan(0);
  // One step down is half the pixels: each side by the square root of a half.
  await expect.poll(widthNow, { timeout: 60_000 }).toBeLessThan(full * 0.8);
  const halved = await widthNow();
  expect(halved / full, "half the pixels, not a quarter yet").toBeGreaterThan(0.6);
  await expect(page.getByText(/fewer pixels/)).toBeVisible();

  // Frames have recovered (the clock above is at 16 ms now) for longer than
  // the governor's two seconds of slow ones.
  await page.waitForTimeout(4000);
  expect(await widthNow(), "the smaller picture stays, with no flapping back").toBe(halved);
});
