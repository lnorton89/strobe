"use client";

/*
 * What a page shows when something in it throws while it runs (W-07): a
 * sentence and two ways out, instead of a frozen or empty page. /play keeps
 * the visitor's scene in the browser, so a reload loses nothing.
 */

export default function RouteError({ retry }: { error: unknown; retry: () => void }) {
  return (
    <div className="mx-auto max-w-2xl px-6 py-24" role="alert">
      <h1 className="font-display text-2xl text-text">Something broke on this page</h1>
      <p className="mt-4 text-secondary">
        Nothing you made is lost: the sandbox keeps your scene in this browser. Try again, or
        reload the page.
      </p>
      <div className="mt-6 flex gap-3">
        <button
          type="button"
          className="border border-hairline-strong px-3 py-2 font-mono text-[11px] uppercase tracking-widest text-bright hover:border-accent hover:text-accent-text"
          onClick={() => retry()}
        >
          Try again
        </button>
        <button
          type="button"
          className="border border-hairline-strong px-3 py-2 font-mono text-[11px] uppercase tracking-widest text-bright hover:border-accent hover:text-accent-text"
          onClick={() => window.location.reload()}
        >
          Reload
        </button>
      </div>
    </div>
  );
}
