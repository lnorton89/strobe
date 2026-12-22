import { readFileSync } from "node:fs";
import path from "node:path";
import { expect, test as base } from "@playwright/test";

/*
 * Every /play spec runs under the site's content policy, and fails when the
 * page does something the policy blocks (D1169). A blocked request or worklet
 * is often caught and turned into a fallback, so nothing else says so: live
 * audio was dead for that reason and every test passed.
 *
 * The page's own policy is a <meta> in the built page. The script host's is a
 * response header, which the test server does not send, so it is added here
 * from the file the deploy sends it from (public/_headers).
 *
 * A spec that breaks the policy on purpose says so with
 * `test.use({ allowedViolations: [/script-src-elem inline/] })`.
 */

const headers = () =>
  readFileSync(path.join(process.cwd(), "out", "_headers"), "utf8").replaceAll("\r\n", "\n");

/** The script host's policy, from the rule the deploy sends it with. */
export const hostPolicy = (): string =>
  /^\/generated\/script-worker\.js\n\s+Content-Security-Policy: (.+)$/m.exec(headers())?.[1] ?? "";

export const test = base.extend<{ allowedViolations: RegExp[]; violations: string[] }>({
  allowedViolations: [[], { option: true }],
  violations: [
    async ({ context, allowedViolations }, use) => {
      const seen: string[] = [];
      await context.exposeFunction("reportViolation", (text: string) => {
        seen.push(text);
      });
      await context.addInitScript(() => {
        document.addEventListener("securitypolicyviolation", (event) => {
          (window as unknown as { reportViolation(text: string): void }).reportViolation(
            `${event.effectiveDirective} ${event.blockedURI} (${event.sourceFile || "page"}:${event.lineNumber})`,
          );
        });
      });
      await context.route("**/generated/script-worker.js", async (route) => {
        const response = await route.fetch();
        await route.fulfill({
          response,
          headers: { ...response.headers(), "content-security-policy": hostPolicy() },
        });
      });
      await use(seen);
      // A report made just now is still on its way here.
      await Promise.all(
        context.pages().map((page) =>
          page.evaluate(() => new Promise((done) => setTimeout(done, 50))).catch(() => undefined),
        ),
      );
      expect(
        seen.filter((text) => !allowedViolations.some((allowed) => allowed.test(text))),
        "the page did nothing its own content policy blocks",
      ).toEqual([]);
    },
    { auto: true },
  ],
});

export { expect };
export type { Page } from "@playwright/test";
