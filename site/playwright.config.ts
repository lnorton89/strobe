import { defineConfig, devices } from "@playwright/test";

/*
 * The port the built site is served on. A second checkout's server left on
 * the default would be reused silently, and the suite would test its build,
 * so a machine with more than one checkout can name another.
 */
const PORT = process.env.PLAYWRIGHT_PORT ?? "4173";

export default defineConfig({
  testDir: "./tests/e2e",
  /*
   * CI runs the /play specs as a step of their own, one worker, because
   * SwiftShader renders them on the CPU and they are timing-sensitive when
   * they share cores (D863). That step sets this, so the rest of the suite
   * runs in parallel in another and nothing runs twice. Unset, a plain
   * `npx playwright test` runs every spec.
   */
  testIgnore: process.env.STROBE_E2E_SKIP_PLAY ? /[\\/]play[^\\/]*\.spec\.ts$/ : undefined,
  fullyParallel: true,
  forbidOnly: !!process.env.CI,
  retries: process.env.CI ? 2 : 0,
  workers: process.env.CI ? 2 : undefined,
  reporter: process.env.CI ? [["html", { open: "never" }], ["github"]] : "html",
  expect: {
    toHaveScreenshot: {
      // A small per-pixel tolerance absorbs font antialiasing differences
      // between machines without hiding a real visual regression.
      maxDiffPixelRatio: 0.02,
      animations: "disabled",
    },
  },
  use: {
    baseURL: `http://localhost:${PORT}`,
    trace: "on-first-retry",
    /*
     * The brand's default presentation is dark, so that is what the suite
     * exercises unless a spec says otherwise. A browser always reports some
     * colour-scheme preference — Playwright's own default is light — so this
     * has to be stated rather than left implicit.
     */
    colorScheme: "dark",
    /*
     * Entrance reveals are driven by an intersection observer, so an element
     * below the fold sits at opacity 0 until it is scrolled to. That makes
     * both screenshots and contrast checks a race. Reduced motion renders
     * every reveal in its final state, which is also the behaviour a visitor
     * with the OS setting gets. tests/e2e/motion.spec.ts covers the animated
     * path explicitly, via page.emulateMedia.
     *
     * Set through contextOptions because `reducedMotion` is not declared on
     * the top-level test-options type in this Playwright version.
     */
    contextOptions: { reducedMotion: "reduce" },
    /*
     * A machine with a Chromium of its own (a container image, a distro
     * package) can point the suite at it rather than downloading the build
     * this Playwright version pins. Unset, Playwright uses its own.
     */
    launchOptions: process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE
      ? { executablePath: process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE }
      : {},
  },
  webServer: {
    // No -s/--single: that rewrites every 404 to index.html and would mask a
    // genuinely broken route. `trailingSlash: true` means each route is its
    // own directory with an index.html, which `serve` resolves on its own.
    command: `npx serve out -l ${PORT}`,
    url: `http://localhost:${PORT}`,
    reuseExistingServer: !process.env.CI,
    timeout: 120_000,
  },
  projects: [
    {
      name: "chromium",
      use: { ...devices["Desktop Chrome"], viewport: { width: 1280, height: 900 } },
    },
  ],
});
