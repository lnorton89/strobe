import Wordmark from "@/components/brand/Wordmark";
import DataTable from "@/components/DataTable";
import FrameTimes from "@/components/FrameTimes";
import { InlineMarkdown } from "@/components/Markdown";
import { Eyebrow } from "@/components/PageHeader";
import Reveal from "@/components/Reveal";
import SceneCard from "@/components/SceneCard";
import Screenshot from "@/components/Screenshot";
import SectionHeading from "@/components/SectionHeading";
import { Action, ArrowLink } from "@/components/Action";
import { CurrentReleaseSentence, ReleaseLink, UntilNextRelease } from "@/components/Release";
import {
  CompatibilityIcon,
  DownloadIcon,
  GitHubIcon,
  PerformIcon,
  PlayIcon,
  ResilienceIcon,
} from "@/components/brand/icons";
import { readFrameTimes } from "@/lib/benchmarks";
import { readPageContent } from "@/lib/page-content";
import { releasedScenes } from "@/lib/release-build";
import { groupScenes, readScenes } from "@/lib/scenes";
import { BADGES, DEFAULT_BRANCH, RELEASE_STAGE, REPO_URL } from "@/lib/site";

/**
 * README.md's comparison table, trimmed to the rows that fit. Every row
 * has its source there, checked 2026-12-19; so does where Synesthesia is ahead.
 */
const COMPARISON = [
  [
    "Scene files",
    "SSF",
    "The same .synScene folders, read as they are",
  ],
  [
    "Platforms",
    "macOS and Windows",
    "Windows is the target; Linux builds; macOS not yet",
  ],
  [
    "Price",
    "Free with a watermark; Standard $199, Pro $399, one-time",
    "Free source-available; run it for pay, do not sell it",
  ],
  [
    "OSC",
    "Pro only",
    "In the one build",
  ],
  [
    "MIDI",
    "Mappable, with feedback and pickup mode; no mapping export in 1.25.4",
    "Mappable, with feedback and soft takeover; plain JSON mappings",
  ],
  [
    "Spout, Syphon, NDI",
    "Spout and Syphon output in Standard; NDI in Pro",
    "Spout and NDI, in and out, in the one build",
  ],
  [
    "Shadertoy",
    "Imports a pasted URL",
    "Imports from the shader's page, with live audio",
  ],
  [
    "Playlists",
    "A countdown per entry",
    "Inherited settings, a tag generator, bar lengths, a time-of-day anchor",
  ],
  [
    "Scene changes",
    "Crossfade or fade to black",
    "Cut, crossfade, fade through black, custom GLSL",
  ],
] as const;

/** What "Play one now" opens: a scene that shows the idea at once, and draws in 9 ms at 720p on a UHD 620 (docs/BENCHMARKS.md). */
const FIRST_PLAY = "/play/?scene=27-leviathan";

/** How many scenes the home page previews; the rest are one click away. */
const SCENE_PREVIEW = 4;

/** Prose under a heading in one of the plain grids. */
const CELL_BODY =
  "text-secondary text-[15px] leading-[1.65] text-pretty [&_code]:font-mono [&_code]:text-[0.9em]";

export default async function Home() {
  const [content, scenes] = await Promise.all([readPageContent("(home)"), readScenes()]);
  const times = readFrameTimes();
  const showPieces = groupScenes(scenes)[0]?.scenes ?? [];
  const released = releasedScenes();
  const behind = scenes.some((scene) => released && !released.slugs.has(scene.slug));

  return (
    <>
      <section className="hero-field relative overflow-hidden">
        <div className="mx-auto max-w-350 px-6 pt-10 pb-12 sm:px-10 sm:pt-12 sm:pb-14">
          <div className="grid gap-12 lg:grid-cols-[minmax(0,0.9fr)_minmax(0,1.1fr)] lg:items-center lg:gap-16">
            <div className="flex flex-col gap-6">
              <h1>
                <Wordmark size="clamp(34px, 3.8vw, 52px)" withMark withDescriptor />
              </h1>
              <p className="text-text font-display text-[30px] leading-[1.12] font-semibold tracking-[-0.02em] text-balance sm:text-[42px]">
                {content.block("tagline")}
              </p>
              <div className="text-secondary text-[17px] leading-[1.65] text-pretty">
                <InlineMarkdown>{content.block("hero-why")}</InlineMarkdown>
              </div>
              <div className="mt-1 flex flex-wrap items-center gap-4">
                <Action href={FIRST_PLAY} variant="primary" icon={PlayIcon}>
                  Play one now
                </Action>
                <Action href="/download/" icon={DownloadIcon}>
                  Download
                </Action>
              </div>
              <p className="text-label flex flex-wrap items-center gap-x-3 gap-y-1 font-mono text-xs leading-relaxed">
                <ReleaseLink
                  suffix={RELEASE_STAGE}
                  className="text-accent-text hover:text-text underline decoration-1 underline-offset-[3px]"
                />
                {BADGES.map((badge) => (
                  <span key={badge}>{badge}</span>
                ))}
                <a
                  href={REPO_URL}
                  target="_blank"
                  rel="noopener noreferrer"
                  className="hover:text-text inline-flex items-center gap-1.5"
                >
                  <GitHubIcon size={13} />
                  Source
                </a>
              </p>
            </div>
            <div className="min-w-0">
              {/* What Strobe draws, not what it looks like: the first thing a visitor wants to see. */}
              <div className="rule-grid grid grid-cols-2">
                {showPieces.slice(0, SCENE_PREVIEW).map((scene) => (
                  <SceneCard key={scene.slug} scene={scene} compact />
                ))}
              </div>
              <div className="mt-4 flex flex-wrap items-center justify-between gap-x-8 gap-y-2">
                <p className="text-secondary text-[14px] leading-[1.6]">{content.block("try")}</p>
                <ArrowLink href="/scenes/">All {scenes.length} scenes</ArrowLink>
              </div>
            </div>
          </div>
        </div>
      </section>

      <section className="border-hairline bg-panel border-y">
        <div className="mx-auto max-w-350 px-6 py-20 sm:px-10 sm:py-24">
          <SectionHeading title="What it does" icon={PerformIcon} />
          <Reveal className="mt-10 grid gap-8 *:min-w-0 lg:grid-cols-[minmax(0,1.7fr)_minmax(0,1fr)] lg:items-center lg:gap-14">
              <Screenshot
                src="/generated/screens/app-control-1080.webp"
                srcSet="/generated/screens/app-control-720.webp 720w, /generated/screens/app-control-1080.webp 1080w, /generated/screens/app-control-1440.webp 1440w"
                sizes="(min-width: 1024px) 800px, 100vw"
                alt="Strobe's control window playing Electric Bloom: the scene library in the middle, the live preview and the scene's controls in the side panel, and the transport, macros and BLACKOUT along the bottom."
                width={1440}
                height={900}
                title="Library"
              />
            <div className="flex flex-col gap-5">
              <p className="text-bright text-[18px] leading-[1.6] text-pretty">
                {content.block("hero-proof")}
              </p>
              {behind ? (
                <UntilNextRelease tag={released?.tag}>
                  <p className="text-secondary text-[14.5px] leading-[1.6]">
                    {content.block("hero-newer")}
                  </p>
                </UntilNextRelease>
              ) : null}
              <div className="flex flex-wrap gap-x-8 gap-y-3">
                <ArrowLink href="/guide/">The user guide</ArrowLink>
                <ArrowLink href="/roadmap/">What the next release adds</ArrowLink>
              </div>
            </div>
          </Reveal>
          <div className="rule-grid mt-10 grid md:grid-cols-2 xl:grid-cols-3">
            {content.items("features").map(({ slug, title, body }, index) => (
              <Reveal
                key={slug}
                delay={Math.min(index * 0.03, 0.15)}
                className="bg-ground flex flex-col gap-3 p-7"
              >
                <h3 className="text-text text-[19px] leading-snug font-semibold tracking-[-0.015em]">
                  {title}
                </h3>
                <div className={CELL_BODY}>
                  <InlineMarkdown>{body}</InlineMarkdown>
                </div>
              </Reveal>
            ))}
          </div>
        </div>
      </section>

      <section className="border-hairline border-b">
        <div className="mx-auto max-w-350 px-6 py-20 sm:px-10 sm:py-24">
          <SectionHeading title="Performance and failure" icon={ResilienceIcon} />
          <div className="mt-10 grid gap-12 *:min-w-0 lg:grid-cols-[minmax(0,1.1fr)_minmax(0,0.9fr)] lg:gap-16">
            <div>
              <p className="text-bright max-w-[62ch] text-[18px] leading-[1.6] text-pretty">
                {content.block("performance")}
              </p>
              <div className="mt-10 flex flex-col gap-8">
                {content.items("performance-items").map(({ slug, title, body }) => (
                  <div key={slug}>
                    <h3 className="text-text text-[17px] leading-snug font-semibold tracking-[-0.01em]">
                      {title}
                    </h3>
                    <div className={`${CELL_BODY} mt-2 max-w-[62ch]`}>
                      <InlineMarkdown>{body}</InlineMarkdown>
                    </div>
                  </div>
                ))}
              </div>
            </div>
            <Reveal>
              <h3 className="text-text text-[17px] leading-snug font-semibold tracking-[-0.01em]">
                Measured frame times
              </h3>
              <div className="mt-4">
                <FrameTimes
                  times={times}
                  titles={new Map(scenes.map((scene) => [scene.slug, scene.title]))}
                />
              </div>
              <div className="text-secondary mt-4 text-[13px] leading-[1.65] [&_code]:font-mono [&_code]:text-[0.9em]">
                <InlineMarkdown>{content.block("performance-source")}</InlineMarkdown>
              </div>
              <ArrowLink
                href={`${REPO_URL}/blob/${DEFAULT_BRANCH}/docs/BENCHMARKS.md`}
                external
                className="mt-4"
              >
                Every machine, in BENCHMARKS.md
              </ArrowLink>
            </Reveal>
          </div>
        </div>
      </section>

      <section className="mx-auto max-w-350 px-6 py-20 sm:px-10 sm:py-24">
        <Reveal>
          <SectionHeading title="Strobe and Synesthesia" note={content.block("compare-note")} />
          <DataTable
            headings={["Area", "Synesthesia", "Strobe"]}
            data={COMPARISON}
            className="mt-9"
          />
          <p className="text-secondary mt-6 max-w-[80ch] text-[15px] leading-[1.65]">
            {content.block("compare-ahead")}
          </p>
          <div className="mt-5 flex flex-wrap gap-x-8 gap-y-3">
            <ArrowLink href={`${REPO_URL}/blob/${DEFAULT_BRANCH}/README.md#strobe-and-synesthesia`} external>
              The full comparison, with sources
            </ArrowLink>
            <ArrowLink href="/compatibility/#3-real-synesthesia-scenes">What was tried with real scenes</ArrowLink>
          </div>
          <p className="text-label mt-6 text-[13px] leading-[1.65]">
            {content.block("compare-disclaimer")}
          </p>
        </Reveal>
      </section>

      <section className="border-hairline bg-panel border-t">
        <Reveal className="mx-auto flex max-w-350 flex-col gap-8 px-6 py-20 sm:px-10 lg:flex-row lg:items-center lg:justify-between lg:gap-16">
          <div>
            <Eyebrow>Project status</Eyebrow>
            <h2 className="text-text mt-4 text-[28px] leading-tight font-semibold tracking-tight">
              <CurrentReleaseSentence />
              {content.block("status-title")}
            </h2>
            <p className="text-secondary mt-3 max-w-[70ch] leading-[1.7]">
              {content.block("status")}
            </p>
            <p className="text-bright mt-3 max-w-[70ch] leading-[1.7]">
              {content.block("status-unverified")}
            </p>
            <p className="text-label mt-6 max-w-[70ch] text-[13px] leading-[1.65]">
              {content.block("licence")}
            </p>
          </div>
          <div className="flex flex-none flex-wrap gap-4">
            <Action href="/compatibility/" variant="primary" icon={CompatibilityIcon}>
              Compatibility
            </Action>
            <Action href="/roadmap/">What comes next</Action>
          </div>
        </Reveal>
      </section>
    </>
  );
}
