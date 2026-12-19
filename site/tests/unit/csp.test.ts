import { readFileSync } from "node:fs";
import path from "node:path";
import { createHash } from "node:crypto";
import { describe, expect, it } from "vitest";
import { inlineScriptHashes, policyFor, withPolicy } from "../../scripts/csp.mjs";

/*
 * The content policy (W-08): the hashes scripts/csp.mjs puts in each page,
 * the headers the site sends everywhere, and the deploy workflow's
 * pre-release rule (W-09). The Playwright run is served by `serve`, which
 * ignores public/_headers, so the file is read here.
 */

const hash = (text: string) => `'sha256-${createHash("sha256").update(text).digest("base64")}'`;

describe("the page policy", () => {
  const html =
    '<html><head><title>x</title><script src="/a.js"></script><script>self.a=1</script>' +
    '<script type="application/json">{"a":1}</script><script id="n">self.b=2</script>' +
    "<script>self.a=1</script></head><body></body></html>";

  it("hashes each inline script that runs, once, and nothing else", () => {
    expect(inlineScriptHashes(html)).toEqual([hash("self.a=1"), hash("self.b=2")]);
  });

  const directive = (policy: string, name: string) =>
    policy.split(";").map((d) => d.trim()).find((d) => d.startsWith(`${name} `));

  it("allows the site's own scripts, wasm and those hashes only", () => {
    const policy = policyFor(html) as string;
    expect(directive(policy, "script-src")).toBe(
      `script-src 'self' 'wasm-unsafe-eval' ${hash("self.a=1")} ${hash("self.b=2")}`,
    );
    expect(
      (directive(policy, "script-src") ?? "").replace("'wasm-unsafe-eval'", ""),
      "no blanket inline, no eval",
    ).not.toContain("unsafe-");
  });

  it("restricts where a page may connect, what a worker is and what is embedded", () => {
    const policy = policyFor(html) as string;
    expect(directive(policy, "object-src")).toBe("object-src 'none'");
    expect(directive(policy, "base-uri")).toBe("base-uri 'none'");
    expect(directive(policy, "worker-src")).toContain("blob:");
    expect(directive(policy, "default-src")).toBe("default-src 'self'");
    const connect = directive(policy, "connect-src") ?? "";
    expect(connect, "the site and a short list of hosts").toContain("'self'");
    expect(connect, "no wildcard").not.toMatch(/\*|https:\s*(;|$)/);
  });

  it("puts one meta first in the head, and a second run replaces it", () => {
    const once = withPolicy(html) as string;
    expect(once).toMatch(/<head><meta http-equiv="Content-Security-Policy" content="script-src /);
    const twice = withPolicy(once) as string;
    expect(twice.match(/Content-Security-Policy/g)?.length, "one policy").toBe(1);
    expect(twice).toBe(once);
  });
});

describe("public/_headers", () => {
  const headers = readFileSync(path.join(process.cwd(), "public", "_headers"), "utf8").replaceAll("\r\n", "\n");
  const block = (rule: string) => headers.split(/\n(?=\/)/).find((b) => b.startsWith(`${rule}\n`)) ?? "";
  const all = block("/*");

  it("sends the transport and permission headers on every path", () => {
    expect(all).toMatch(/Strict-Transport-Security: max-age=\d{7,}/);
    expect(all).toContain("Permissions-Policy: microphone=(self), camera=()");
    expect(all).toContain("X-Content-Type-Options: nosniff");
    expect(all).toContain("X-Frame-Options: DENY");
  });

  it("gives the script host a policy of its own that allows eval and no connection, and no other rule sets one", () => {
    const host = block("/generated/script-worker.js");
    expect(host).toContain("script-src 'unsafe-eval'");
    expect(host).toContain("connect-src 'none'");
    const setters = headers.match(/^\s+Content-Security-Policy:/gm) ?? [];
    expect(setters.length, "one rule, so the policies are never combined").toBe(1);
  });
});

describe("the deploy workflow", () => {
  it("skips a pre-release but still runs when started by hand", () => {
    const workflow = readFileSync(path.join(process.cwd(), "..", ".github", "workflows", "deploy-site.yml"), "utf8");
    expect(workflow).toContain("github.event_name != 'release' || !github.event.release.prerelease");
  });
});
