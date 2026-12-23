import type { Metadata } from "next";
import ActivityFeed from "@/components/ActivityFeed";
import Disclosure from "@/components/Disclosure";
import DocBody from "@/components/DocBody";
import { InlineMarkdown } from "@/components/Markdown";
import PageHeader from "@/components/PageHeader";
import { UntilNextRelease } from "@/components/Release";
import Reveal from "@/components/Reveal";
import SectionHeading from "@/components/SectionHeading";
import { ArrowLink, GridFill, SourceNote } from "@/components/ui";
import { DownloadIcon, GitHubIcon, GuideIcon, RoadmapIcon } from "@/components/brand/icons";
import { CONTAINER } from "@/lib/constants";
import { COMMITS_URL, fetchCommits } from "@/lib/github";
import { isShallow, readGitLog } from "@/lib/git-log";
import { pageMetadata } from "@/lib/og/metadata";
import { nextListTag } from "@/lib/release";
import { releasedScenes } from "@/lib/release-build";
import { readScenes } from "@/lib/scenes";
import { readPageContent } from "@/lib/page-content";
import { hasDecision, linkRepoFile, readRepoDoc, splitRoadmap } from "@/lib/repo-docs";

export const metadata: Metadata = pageMetadata("/roadmap/", {
  title: "Roadmap",
  description:
    "Strobe's roadmap: what is built, what comes next, what is verified and on which machine, the known gaps, and the repository's recent activity.",
});

const JUMP =
  "text-accent-text hover:text-text panel-hover text-[13px] font-semibold tracking-widest uppercase underline decoration-1 underline-offset-4";

export default async function RoadmapPage() {
  const [document, content, commits] = await Promise.all([
    readRepoDoc("docs/ROADMAP.md"),
    readPageContent("roadmap"),
    /*
     * The build's copy of the commit feed, prerendered into the HTML so the
     * section is correct without JavaScript and when GitHub cannot be reached.
     * `fetchCommits` never rejects, so a build behind a firewall or with the
     * API rate-limited produces the section's static fallback rather than
     * failing the deploy. The timeout is what stops a hung request hanging it.
     */
    fetchCommits({ timeoutMs: 5000, revalidateSeconds: 900 }),
  ]);
  const { body, updated } = splitRoadmap(document);
  const next = content.items("next-release");
  /*
   * The list is written by hand, so it says which release it is ahead of by
   * naming a scene it promises, or the decision behind a feature with no
   * scene (D1226): once a release ships that, a build
   * leaves the list out instead of calling the download's own features
   * "not in the download yet" (D1196). A name that is neither would keep
   * the list up for good, so it fails the build.
   */
  const until = content.block("next-release-until").trim();
  if (!hasDecision(until) && !(await readScenes()).some((scene) => scene.slug === until)) {
    throw new Error(
      `roadmap/content.md: @next-release-until names ${until}, which is neither a scene in scenes/ nor a decision`,
    );
  }
  const ahead = nextListTag(until, releasedScenes());

  /*
   * The history the section's windows are measured against, read from the
   * repository this site is built inside rather than from the API, which
   * pages at a hundred commits a request.
   */
  const history = readGitLog();

  if (commits.length === 0) {
    console.warn(
      "[roadmap] GitHub returned no commits at build time; the activity feed" +
        " will ship the repository's own log and fill in from the browser.",
    );
  }
  if (history.length === 0) {
    console.warn(
      "[roadmap] git returned no commits at build time; the activity feed's" +
        " windows will cover only the commits the API returned.",
    );
  } else if (isShallow()) {
    console.warn(
      "[roadmap] the checkout is shallow, so the activity feed's history" +
        " reaches only as far back as the clone depth.",
    );
  }

  return (
    <article className="pb-28">
      <PageHeader
        section="Roadmap"
        note={updated ? `docs/ROADMAP.md · updated ${updated}` : "docs/ROADMAP.md"}
        icon={RoadmapIcon}
        title="What is built, and what comes next."
        lede={content.block("lede")}
      />

      <nav aria-label="On this page" className={`${CONTAINER} flex flex-wrap gap-x-8 gap-y-3 pt-8`}>
        <UntilNextRelease tag={ahead}>
          <a href="#next-release" className={JUMP}>Next release</a>
        </UntilNextRelease>
        <a href="#now" className={JUMP}>Now</a>
        <a href="#next-in-priority-order" className={JUMP}>After that</a>
        <a href="#known-gaps-in-what-exists" className={JUMP}>Known gaps</a>
      </nav>

      <UntilNextRelease tag={ahead}>
        <section className={`${CONTAINER} pt-14`}>
          <SectionHeading
            id="next-release"
            title="In the next release"
            note="Built and merged, not in the download yet"
            icon={DownloadIcon}
          />
          <div className="rule-grid mt-9 grid sm:grid-cols-2 lg:grid-cols-4">
            {next.map(({ slug, title, body: text }) => (
              <div key={slug} className="bg-panel flex flex-col gap-2 p-6">
                <h3 className="text-text text-[16px] leading-snug font-semibold tracking-[-0.01em]">
                  {title}
                </h3>
                <div className="text-secondary text-[14.5px] leading-[1.6] text-pretty">
                  <InlineMarkdown>{text}</InlineMarkdown>
                </div>
              </div>
            ))}
            <GridFill count={next.length} columns={{ base: 1, sm: 2, lg: 4 }} />
          </div>
        </section>
      </UntilNextRelease>

      <section className={`${CONTAINER} pt-14`}>
        <SectionHeading
          title="Recent activity"
          note={content.block("activity-note")}
          icon={GitHubIcon}
        />
        <Reveal className="mt-9">
          <ActivityFeed
            history={history}
            initial={commits}
            fallback={content.block("activity-fallback")}
          />
          <div className="mt-6">
            <ArrowLink href={COMMITS_URL} external>
              The full commit log
            </ArrowLink>
          </div>
        </Reveal>
      </section>

      <section className={`${CONTAINER} pt-24 pb-12`}>
        <SectionHeading title="The full record" note="docs/ROADMAP.md" icon={GuideIcon} />
        <SourceNote className="mt-10">
          {linkRepoFile(
            linkRepoFile(content.block("source"), "docs/ROADMAP.md"),
            "docs/STATUS_AUDIT.md",
          )}
        </SourceNote>
      </section>

      {/*
        The document itself, open: on this page it is the content. Links into
        it from the other pages land on its anchors.
      */}
      <div className={CONTAINER}>
        <Disclosure summary={content.block("document")} defaultOpen>
          <DocBody markdown={body} tocLabel="Roadmap" />
        </Disclosure>
      </div>
    </article>
  );
}
