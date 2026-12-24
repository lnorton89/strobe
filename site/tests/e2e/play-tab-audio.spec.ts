import { expect, test, type Page } from "./policy";

/*
 * Another tab's sound as the audio source (D1280), through the page: the
 * strip that says what to tick, each answer to the browser's picker, the
 * browser's own Stop, and choosing something else while a tab is shared. The
 * picker is a stand-in that hands back a real stream (a tone and a blank
 * picture), so the sound goes the whole way to the shader; the real picker
 * is not here, and needs a person.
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

type Answer = "share" | "no-audio" | "cancel";
type Spy = Window & { answer: Answer; shared: MediaStreamTrack[]; asked: number };

/** A scene that is red while it hears something, and a stand-in picker. */
async function openPage(page: Page, support = true) {
  await page.addInitScript(
    ({ stored, support }) => {
      window.localStorage.setItem("strobe.play.scene", stored);
      const spy = window as unknown as Spy;
      spy.answer = "share";
      spy.shared = [];
      spy.asked = 0;
      const devices = navigator.mediaDevices;
      const known = devices.getSupportedConstraints();
      devices.getSupportedConstraints = () => ({ ...known, suppressLocalAudioPlayback: support });
      devices.getDisplayMedia = async () => {
        spy.asked += 1;
        if (!navigator.userActivation.isActive) throw new DOMException("no click", "InvalidStateError");
        if (spy.answer === "cancel") throw new DOMException("Permission denied", "NotAllowedError");
        const stream = document.createElement("canvas").captureStream();
        if (spy.answer === "share") {
          const context = new AudioContext();
          const tone = context.createOscillator();
          const out = context.createMediaStreamDestination();
          // Quieter than a microphone's room noise may be: in a tab it counts (D1341).
          const quiet = new GainNode(context, { gain: 0.005 });
          tone.connect(quiet).connect(out);
          tone.start();
          for (const track of out.stream.getAudioTracks()) stream.addTrack(track);
        }
        spy.shared.push(...stream.getTracks());
        return stream;
      };
    },
    {
      stored: JSON.stringify({
        title: "heard",
        files: { "main.glsl": "vec4 renderMain() { return vec4(step(0.02, syn_Level), 0.0, 0.0, 1.0); }\n" },
      }),
      support,
    },
  );
  await page.goto("/play/");
  await expect(page.getByText(/^Compiled · /)).toBeVisible({ timeout: 60_000 });
}

const source = (page: Page) => page.locator("#play-audio");
const strip = (page: Page) => page.getByTestId("play-tab-audio");
const answerWith = (page: Page, answer: Answer) =>
  page.evaluate((value) => {
    (window as unknown as Spy).answer = value;
  }, answer);
const tracks = (page: Page) =>
  page.evaluate(() =>
    (window as unknown as Spy).shared.map((track) => `${track.kind} ${track.readyState}`).sort(),
  );
const red = (page: Page) =>
  page.evaluate(() => {
    const canvas = document.querySelector<HTMLCanvasElement>("section[aria-label=Preview] canvas");
    const copy = document.createElement("canvas");
    copy.width = copy.height = 1;
    const context = copy.getContext("2d");
    if (!canvas || !context) return -1;
    context.drawImage(canvas, 0, 0, 1, 1);
    return context.getImageData(0, 0, 1, 1).data[0] ?? -1;
  });

async function shareTab(page: Page) {
  await source(page).selectOption("tab");
  await strip(page).getByRole("button", { name: "Choose a tab" }).click();
}

test("another tab's sound drives the picture, and stopping the share leaves silence", async ({ page }) => {
  await openPage(page);
  await source(page).selectOption("silent");
  await expect.poll(() => red(page), "silence is dark").toBe(0);

  await source(page).selectOption("tab");
  await expect(strip(page)).toContainText("tick “Share tab audio”");
  expect(await page.evaluate(() => (window as unknown as Spy).asked), "the instructions come first").toBe(0);
  await strip(page).getByRole("button", { name: "Choose a tab" }).click();
  await expect(source(page)).toHaveValue("tab");
  await expect(strip(page), "the instructions have done their job").toHaveCount(0);
  await expect.poll(() => red(page), { message: "the tone lights it", timeout: 15_000 }).toBeGreaterThan(200);
  expect(await tracks(page), "only the sound is kept").toEqual(["audio live", "video ended"]);

  // A track stopped by its own page fires no event; the browser's bar does.
  await page.evaluate(() => {
    for (const track of (window as unknown as Spy).shared) {
      track.stop();
      track.dispatchEvent(new Event("ended"));
    }
  });
  await expect(source(page)).toHaveValue("silent");
  await expect(strip(page)).toContainText("Sharing stopped");
  await expect.poll(() => red(page), { message: "and it goes dark", timeout: 15_000 }).toBe(0);

  await strip(page).getByRole("button", { name: "Try again" }).click();
  await expect(source(page), "sharing again works").toHaveValue("tab");
});

test("closing the picker keeps the source, and a share without sound offers another go", async ({ page }) => {
  await openPage(page);
  await answerWith(page, "cancel");
  await shareTab(page);
  await expect(strip(page)).toContainText("Nothing was shared");
  await expect(source(page)).toHaveValue("synthetic");

  await answerWith(page, "no-audio");
  await strip(page).getByRole("button", { name: "Try again" }).click();
  await expect(strip(page)).toContainText("came without its sound");
  await expect(source(page)).toHaveValue("synthetic");
  expect(await tracks(page), "the picture is not left running").toEqual(["video ended"]);

  await answerWith(page, "share");
  await strip(page).getByRole("button", { name: "Try again" }).click();
  await expect(source(page)).toHaveValue("tab");
});

test("choosing another source stops the share", async ({ page }) => {
  await openPage(page);
  await shareTab(page);
  await expect(source(page)).toHaveValue("tab");
  await source(page).selectOption("synthetic");
  await expect(source(page)).toHaveValue("synthetic");
  expect(await tracks(page)).toEqual(["audio ended", "video ended"]);
  await expect(strip(page), "leaving by choice is not a stopped share").toHaveCount(0);
});

test("a browser that shares no sound is told which ones do", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await openPage(page, false);
  await expect(source(page).locator("option[value=tab]")).toHaveCount(0);
  await expect(source(page).locator("option[disabled]")).toHaveText(/Chrome or Edge/);
  expect(
    await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth),
    "a menu is as wide as its longest line, and this one fits a phone",
  ).toBeLessThanOrEqual(0);
});
