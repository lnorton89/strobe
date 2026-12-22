import { FRAME_BUDGET_MS, type FrameTime } from "@/lib/benchmarks";

/*
 * Measured frame times, as a table with a bar under each scene's name, grouped
 * by machine. A real table, so the numbers read without the bars; the bars show
 * the budget at a glance, and one that runs past twice the budget stops at the
 * edge, with the number still there.
 */

/** The bar's full width, in multiples of the budget. */
const SCALE = 2;

export default function FrameTimes({
  times,
  titles,
}: {
  times: readonly FrameTime[];
  /** The scenes' display names, by slug. */
  titles: ReadonlyMap<string, string>;
}) {
  const machines = [...new Set(times.map((time) => time.machine))];
  return (
    <div className="border-hairline overflow-x-auto border" tabIndex={0} role="region" aria-label="Measured frame times">
      <table className="w-full border-collapse text-left">
        <thead className="sr-only">
          <tr>
            <th scope="col">Scene</th>
            <th scope="col">Size</th>
            <th scope="col">Milliseconds a frame</th>
          </tr>
        </thead>
        {machines.map((machine) => (
          <tbody key={machine} className="border-hairline not-first-of-type:border-t">
            <tr className="bg-panel">
              <th scope="rowgroup" colSpan={3} className="text-label px-4 py-2.5 font-mono text-[11px] font-medium">
                {machine}
              </th>
            </tr>
            {times
              .filter((time) => time.machine === machine)
              .map(({ slug, size, ms }) => {
                const over = ms > FRAME_BUDGET_MS;
                return (
                  <tr key={slug} className="border-hairline border-t">
                    <th scope="row" className="min-w-40 px-4 py-2 font-normal">
                      <span className="text-bright block text-[13px] leading-snug">
                        {titles.get(slug) ?? slug}
                      </span>
                      <span aria-hidden="true" className="bg-panel relative mt-1.5 block h-1">
                        <span
                          className={`absolute inset-y-0 left-0 ${over ? "bg-magenta" : "bg-accent"}`}
                          style={{ width: `${Math.min(ms / (FRAME_BUDGET_MS * SCALE), 1) * 100}%` }}
                        />
                        {/* The budget, half way along: the guide's fine calibration tick. */}
                        <span className="bg-text absolute -inset-y-px left-1/2 w-px" />
                      </span>
                    </th>
                    <td className="text-label px-3 py-2 text-right font-mono text-[11px] whitespace-nowrap">
                      {size}
                    </td>
                    <td className={`px-4 py-2 text-right font-mono text-[13px] whitespace-nowrap tabular-nums ${over ? "text-text" : "text-secondary"}`}>
                      {ms.toFixed(1)} ms
                    </td>
                  </tr>
                );
              })}
          </tbody>
        ))}
      </table>
    </div>
  );
}
