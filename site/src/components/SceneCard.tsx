import Link from "next/link";
import { UntilNextRelease } from "@/components/Release";
import { cardDescription, type SceneSummary } from "@/lib/scenes";

/*
 * One scene from the library: its own thumbnail, its title, and the facts a
 * performer picks a scene by — tier, passes, controls, whether it is
 * scripted. The thumbnail is a real frame of the scene (guide section 7), and
 * it carries no decorative caption over it.
 *
 * The whole card opens the scene in the browser sandbox: the title's link
 * stretches over it, so there is one link to tab to and one name to announce.
 */

const FACT = "text-label font-mono text-[10px] tracking-[0.12em] uppercase";

export default function SceneCard({
  scene,
  detailed = false,
  compact = false,
  newSince,
}: {
  scene: SceneSummary;
  /** Adds the description and tags, for the library page. */
  detailed?: boolean;
  /** Just the picture and the name, loaded at once: for the first screen. */
  compact?: boolean;
  /** The release this scene is not in, when the build knows it is not. */
  newSince?: string;
}) {
  const facts = [
    scene.tier !== undefined ? `Tier ${scene.tier}` : undefined,
    scene.passes > 0 ? `${scene.passes + 1} passes` : "1 pass",
    `${scene.controls} control${scene.controls === 1 ? "" : "s"}`,
    scene.hasScript ? "script.js" : undefined,
  ].filter((fact): fact is string => fact !== undefined);

  // The compact cards stand right under the page's title.
  const Heading = compact ? "h2" : "h3";

  return (
    <article className="group bg-panel hover:bg-panel-raised panel-hover relative flex min-w-0 flex-col">
      <div className="bg-code-ground relative aspect-video overflow-hidden">
        {scene.thumbnail ? (
          // eslint-disable-next-line @next/next/no-img-element
          <img
            src={scene.thumbnail}
            alt={`A frame of ${scene.title}`}
            width={640}
            height={360}
            loading={compact ? "eager" : "lazy"}
            decoding="async"
            className="block h-full w-full object-cover"
          />
        ) : null}
        {/* Inside the frame's corner on a solid ground, so it reads over any picture. */}
        <UntilNextRelease tag={newSince}>
          <span className="bg-ground text-accent-text absolute right-0 bottom-0 px-2.5 py-1 font-mono text-[10px] tracking-[0.12em] uppercase">
            Next release
          </span>
        </UntilNextRelease>
      </div>
      <div className={`flex flex-1 flex-col gap-2.5 ${compact ? "px-4 py-3" : "p-5"}`}>
        <div className="flex items-baseline justify-between gap-3">
          <Heading className="text-text min-w-0 text-[16px] leading-snug font-semibold tracking-[-0.01em]">
            <Link
              href={`/play/?scene=${scene.slug}`}
              prefetch={false}
              aria-label={`Open ${scene.title} in Play`}
              className="after:absolute after:inset-0 group-hover:underline group-hover:underline-offset-[3px] focus-visible:outline-none focus-visible:after:outline-2 focus-visible:after:-outline-offset-2 focus-visible:after:outline-accent-text"
            >
              {scene.title}
            </Link>
          </Heading>
          {compact ? null : (
            <span className="text-label flex-none font-mono text-[10px] max-sm:hidden">
              {scene.slug.slice(0, 2)}
            </span>
          )}
        </div>
        {compact ? null : <p className={FACT}>{facts.join(" · ")}</p>}
        {detailed ? (
          <>
            {/*
              Clamped: the longest descriptions are a dozen lines of notes to
              whoever edits the scene, and they set the height of their whole
              row. Their full text is in the app and the scene's file.
            */}
            <p className="text-secondary line-clamp-3 sm:line-clamp-4 text-[13.5px] leading-[1.6]">
              {cardDescription(scene.description)}
            </p>
            {/*
              Only a credit to someone else. The library is Strobe's own, under
              the licence the page states, so most would only repeat that.
            */}
            {scene.credit && !/^(original )?strobe\b/i.test(scene.credit) ? (
              <p className="text-label text-[12px] leading-normal">{scene.credit}</p>
            ) : null}
            {scene.tags.length > 0 ? (
              <ul aria-label="Tags" className="mt-auto flex list-none flex-wrap gap-1.5 pt-2 max-sm:hidden">
                {scene.tags.map((tag) => (
                  <li
                    key={tag}
                    className="border-hairline text-secondary border px-2 py-0.5 font-mono text-[10.5px]"
                  >
                    {tag}
                  </li>
                ))}
              </ul>
            ) : null}
          </>
        ) : null}
      </div>
    </article>
  );
}
