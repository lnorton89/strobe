// ============================================================================
// Script:       scripts/remote-relay.mjs
// Description:  Serves the working tree's remote page on this computer and
//               relays its WebSocket to a Strobe on the LAN, so a page change
//               can be tried against a running show without rebuilding or
//               reinstalling that Strobe.
//
// Dependencies: Node 18 or later (no packages)
// ============================================================================
//
//   node scripts/remote-relay.mjs 10.1.10.155:47812 [--port 8787] [--lan]
//
// Then open the address it prints. The page is read from disk on every
// request, so a reload shows an edit.
//
// What it does to the socket: the Strobe accepts a socket only from its own
// page (Host and Origin, D252), so the relay rewrites the upgrade request's
// Host and Origin to the Strobe's own before passing the bytes through
// untouched. Pairing still happens on that Strobe's screen and the token is
// still the page's; the relay sees the traffic but stores nothing.
//
// A Strobe from before D763 speaks version 1 only: the page notices and
// shows the Show tab's transport alone.
//
// By default it listens on this computer only (127.0.0.1). `--lan` listens on
// every interface so a phone can open it; use that only on a network you
// trust, as for the remote itself.

import { createServer } from "node:http";
import { connect } from "node:net";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const root = join(here, "..");
const page = join(root, "crates", "strobe-remote", "src", "server", "controller.html");
const assets = {
  "/manifest.webmanifest": [join(root, "crates", "strobe-remote", "src", "server", "manifest.webmanifest"), "application/manifest+json"],
  "/sw.js": [join(root, "crates", "strobe-remote", "src", "server", "sw.js"), "text/javascript; charset=utf-8"],
  "/icon.svg": [join(root, "assets", "brand", "icon.svg"), "image/svg+xml"],
  "/icon-192.png": [join(root, "assets", "brand", "icon-192.png"), "image/png"],
  "/icon-512.png": [join(root, "assets", "brand", "icon-512.png"), "image/png"],
  "/icon-maskable-512.png": [join(root, "assets", "brand", "icon-maskable-512.png"), "image/png"],
};

const args = process.argv.slice(2);
const strobe = args.find((a) => !a.startsWith("--"));
const portAt = args.indexOf("--port");
const port = portAt >= 0 ? Number(args[portAt + 1]) : 8787;
const bind = args.includes("--lan") ? "0.0.0.0" : "127.0.0.1";
const match = strobe && /^([0-9.]+):([0-9]+)$/.exec(strobe);
if (!match) {
  console.error("usage: node scripts/remote-relay.mjs <strobe-ip>:<port> [--port 8787] [--lan]");
  process.exit(2);
}
const [, strobeHost, strobePort] = match;

const server = createServer((request, response) => {
  const path = request.url.split("?")[0];
  try {
    if (path === "/" || path === "/index.html") {
      response.writeHead(200, { "Content-Type": "text/html; charset=utf-8", "Cache-Control": "no-store" });
      response.end(readFileSync(page));
      return;
    }
    const asset = assets[path];
    if (asset) {
      response.writeHead(200, { "Content-Type": asset[1], "Cache-Control": "no-store" });
      response.end(readFileSync(asset[0]));
      return;
    }
  } catch (error) {
    response.writeHead(500, { "Content-Type": "text/plain" });
    response.end(String(error));
    return;
  }
  response.writeHead(404, { "Content-Type": "text/plain" });
  response.end("Not here.");
});

server.on("upgrade", (request, client, head) => {
  if (request.url !== "/ws") {
    client.destroy();
    return;
  }
  const upstream = connect(Number(strobePort), strobeHost, () => {
    const lines = [`GET /ws HTTP/1.1`];
    for (let i = 0; i < request.rawHeaders.length; i += 2) {
      const name = request.rawHeaders[i];
      const lower = name.toLowerCase();
      if (lower === "host" || lower === "origin") {
        continue;
      }
      lines.push(`${name}: ${request.rawHeaders[i + 1]}`);
    }
    lines.push(`Host: ${strobeHost}:${strobePort}`);
    lines.push(`Origin: ${"http"}://${strobeHost}:${strobePort}`);
    upstream.write(lines.join("\r\n") + "\r\n\r\n");
    if (head && head.length) {
      upstream.write(head);
    }
    upstream.pipe(client);
    client.pipe(upstream);
  });
  const close = () => {
    upstream.destroy();
    client.destroy();
  };
  upstream.on("error", (error) => {
    console.error(`relay: ${strobeHost}:${strobePort}: ${error.message}`);
    close();
  });
  client.on("error", close);
  upstream.on("close", close);
  client.on("close", close);
});

server.listen(port, bind, () => {
  const shown = bind === "0.0.0.0" ? "this computer's LAN address" : "127.0.0.1";
  console.log(`relay: open ${"http"}://${bind === "0.0.0.0" ? "<" + shown + ">" : shown}:${port}/ , controlling ${strobeHost}:${strobePort}`);
});
