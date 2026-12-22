import type { Metadata } from "next";
import PageHeader from "@/components/PageHeader";
import { UntilNextRelease } from "@/components/Release";
import Reveal from "@/components/Reveal";
import SceneCard from "@/components/SceneCard";
import SectionHeading from "@/components/SectionHeading";
import ShellBlock from "@/components/ShellBlock";
import { GridFill, Prose, SourceNote } from "@/components/ui";
import { ScenesIcon, ShellIcon } from "@/components/brand/icons";
import { CONTAINER } from "@/lib/constants";
import { pageMetadata } from "@/lib/og/metadata";
import { releasedScenes } from "@/lib/release-build";
import { groupScenes, readScenes } from "@/lib/scenes";
import { DEFAULT_BRANCH, REPO_URL } from "@/lib/site";

export const metadata: Metadata = pageMetadata("/scenes/", {
  title: "Scenes",
  description:
    "Original audio-reactive scenes for Strobe: a black hole, a jellyfish, ink in water, liquid chrome and more. Pick one and it plays in your browser, nothing to install.",
});

export default async function ScenesPage() {
  const scenes = await readScenes();
  const groups = groupScenes(scenes);
  const released = releasedScenes();
  const newer = released ? scenes.filter((scene) => !released.slugs.has(scene.slug)).length : 0;

  return (
    <article className="pb-28">
      <PageHeader
        section="Scenes"
        note={`${scenes.length} scenes · scenes/ in the repository`}
        icon={ScenesIcon}
        title="Pick a scene and it plays."
        lede={`${scenes.length} original scenes that move with sound. Pick one and it opens here in your browser, with its controls and its code; nothing to install.`}
      />

      <div className={`${CONTAINER} pt-8`}>
        {newer > 0 ? (
          <UntilNextRelease tag={released?.tag}>
            <p className="text-secondary mb-6 max-w-[80ch] text-[15px] leading-[1.65]">
              All of them play in the browser. The current download has {scenes.length - newer}; the{" "}
              {newer} marked <span className="text-accent-text font-mono text-[12px]">NEXT RELEASE</span>{" "}
              come with the next one.
            </p>
          </UntilNextRelease>
        ) : null}
        <nav aria-label="Scene groups" className="flex flex-wrap gap-x-8 gap-y-3">
          {groups.map((group) => (
            <a
              key={group.id}
              href={`#${group.id}`}
              className="text-accent-text hover:text-text panel-hover text-[13px] font-semibold tracking-widest uppercase underline decoration-1 underline-offset-4"
            >
              {group.title} ({group.scenes.length})
            </a>
          ))}
        </nav>
      </div>

      {groups.map((group) => (
        <section key={group.id} className={`${CONTAINER} pt-14`}>
          <SectionHeading id={group.id} title={group.title} note={group.note} />
          <div className="rule-grid mt-8 grid sm:grid-cols-2 lg:grid-cols-3 xl:grid-cols-4">
            {group.scenes.map((scene, index) => (
              <Reveal key={scene.slug} delay={Math.min((index % 4) * 0.03, 0.12)} className="flex">
                <SceneCard
                  scene={scene}
                  detailed
                  newSince={released && !released.slugs.has(scene.slug) ? released.tag : undefined}
                />
              </Reveal>
            ))}
            <GridFill count={group.scenes.length} columns={{ base: 1, sm: 2, lg: 3, xl: 4 }} />
          </div>
        </section>
      ))}

      <section className={`${CONTAINER} pt-24`}>
        <SectionHeading title="A scene is a folder" note=".synScene" icon={ShellIcon} />
        <div className="mt-9 grid gap-10 *:min-w-0 lg:grid-cols-2 lg:items-start">
          <Reveal>
            <Prose>
              {
                "Every scene is a Synesthesia scene folder: `main.glsl` for the shader, `scene.json` for its controls, passes and tags, and an optional `script.js`. Strobe reads them unchanged, and its own extensions are extra keys Synesthesia ignores.\n\nThe bench renders every scene and writes a frame and a timing for each, and a contact sheet."
              }
            </Prose>
          </Reveal>
          <Reveal delay={0.05}>
            <ShellBlock
              lines={[
                "cargo run --release -p strobe-bench -- --size 1280x720",
                { out: "target/bench/contact-sheet.png  results.md  <scene>.png" },
              ]}
              title="Render the library"
            />
          </Reveal>
        </div>
        <SourceNote className="mt-14">
          {`The scenes in \`scenes/\` are original work under the project's licence, MIT with the Commons Clause. Timings on llvmpipe, the T480, the GTX 1080 Ti and the RX 580 are in [docs/BENCHMARKS.md](${REPO_URL}/blob/${DEFAULT_BRANCH}/docs/BENCHMARKS.md).`}
        </SourceNote>
      </section>
    </article>
  );
}
