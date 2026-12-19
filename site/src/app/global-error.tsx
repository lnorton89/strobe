"use client";

/*
 * The last resort, for an error in the root layout itself (W-07). It
 * replaces the layout, so it brings its own document and plain styling.
 */

export default function GlobalError() {
  return (
    <html lang="en">
      <body style={{ background: "#0b0b0f", color: "#e8e8ee", fontFamily: "system-ui, sans-serif", padding: "6rem 1.5rem" }}>
        <div role="alert" style={{ maxWidth: "40rem", margin: "0 auto" }}>
          <h1>Something broke</h1>
          <p>Nothing you made is lost: the sandbox keeps your scene in this browser.</p>
          <button type="button" onClick={() => window.location.reload()}>
            Reload
          </button>
        </div>
      </body>
    </html>
  );
}
