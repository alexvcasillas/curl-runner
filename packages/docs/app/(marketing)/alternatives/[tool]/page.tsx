import type { Metadata } from 'next';
import Link from 'next/link';
import { notFound } from 'next/navigation';
import { ButtonLink } from '@/components/site/ButtonLink';
import { CodePane } from '@/components/site/CodePane';
import { Eyebrow } from '@/components/site/Eyebrow';
import { GITHUB_URL, SiteHeader } from '@/components/site/SiteHeader';
import { Yaml } from '@/components/site/Yaml';
import {
  ALTERNATIVE_PAGES,
  ALTERNATIVE_PAGES_CHECKED,
  type CodeSample,
  getAlternativePage,
  PARALLEL_YAML,
  SUITE_FILENAME,
  SUITE_YAML,
  WORKFLOW_FILENAME,
  WORKFLOW_YAML,
} from '@/lib/alternative-pages';
import { pageMetadata } from '@/lib/site';

interface Props {
  params: Promise<{ tool: string }>;
}

export const dynamicParams = false;

export function generateStaticParams() {
  return ALTERNATIVE_PAGES.map((p) => ({ tool: p.slug }));
}

export async function generateMetadata({ params }: Props): Promise<Metadata> {
  const { tool } = await params;
  const page = getAlternativePage(tool);
  if (!page) {
    return {};
  }
  return pageMetadata({
    title: page.metaTitle,
    description: page.description,
    path: `/alternatives/${page.slug}`,
  });
}

const H2 = 'm-0 text-[clamp(28px,4vw,40px)] leading-[1.1] font-bold tracking-[-0.035em] text-fg';
const CELL = 'border-b border-hairline px-5 py-4 align-top';
const LINK = 'text-fg underline underline-offset-2 hover:text-white';

function Sample({ sample }: { sample: CodeSample }) {
  return (
    <CodePane filename={sample.filename} copyText={sample.code}>
      {sample.lang === 'yaml' ? (
        <Yaml source={sample.code} />
      ) : (
        <pre className="m-0 overflow-x-auto p-5 font-mono text-[13px] leading-[1.7] text-fg">
          {sample.code}
        </pre>
      )}
    </CodePane>
  );
}

/** Renders backtick spans in short copy as code. */
function Inline({ text }: { text: string }) {
  return (
    <>
      {text.split('`').map((part, i) =>
        i % 2 === 1 ? (
          <code key={i} className="font-mono text-[0.92em] text-fg">
            {part}
          </code>
        ) : (
          part
        ),
      )}
    </>
  );
}

function Bullets({ items }: { items: readonly string[] }) {
  return (
    <ul className="m-0 flex list-disc flex-col gap-2.5 pl-5 text-[15px] leading-[1.6] marker:text-fg-tertiary">
      {items.map((t) => (
        <li key={t}>
          <Inline text={t} />
        </li>
      ))}
    </ul>
  );
}

export default async function AlternativePageRoute({ params }: Props) {
  const { tool } = await params;
  const page = getAlternativePage(tool);
  if (!page) {
    notFound();
  }

  return (
    <>
      <SiteHeader active="alternatives" />
      <main id="main-content">
        <section className="mx-auto max-w-[1200px] px-6 pt-24 pb-14">
          <Eyebrow>
            <Link href="/alternatives" className="hover:text-white">
              Alternatives
            </Link>
          </Eyebrow>
          <h1 className="mt-4 mb-0 max-w-[18ch] text-[clamp(40px,6vw,72px)] leading-[1.02] font-bold tracking-[-0.045em] text-fg">
            {page.h1}
          </h1>
          <p className="mt-6 mb-0 max-w-2xl text-[19px] leading-[1.6] text-fg-secondary">
            {page.intro}
          </p>
          <div className="mt-8 flex flex-wrap gap-3">
            <ButtonLink href="/downloads" variant="primary" size="lg">
              Install curl-runner
            </ButtonLink>
            <ButtonLink href="/docs/quick-start" variant="secondary" size="lg">
              Quick start
            </ButtonLink>
          </div>
        </section>

        <section aria-label="Comparison" className="mx-auto max-w-[1200px] px-6 pb-6">
          <div
            className="overflow-x-auto rounded-[14px] border border-line focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-brand"
            // biome-ignore lint/a11y/noNoninteractiveTabindex: keyboard-scrollable region
            tabIndex={0}
            role="region"
            aria-label={`curl-runner and ${page.tool} comparison table`}
          >
            <table className="w-full min-w-[640px] border-collapse text-sm">
              <thead>
                <tr className="text-left">
                  <th scope="col" className="w-[20%] border-b border-line px-5 py-4">
                    <span className="sr-only">Feature</span>
                  </th>
                  <th
                    scope="col"
                    className="border-b border-line bg-surface px-5 py-4 font-semibold text-fg"
                  >
                    curl-runner
                  </th>
                  <th scope="col" className="border-b border-line px-5 py-4 font-semibold text-fg">
                    {page.tool}
                  </th>
                </tr>
              </thead>
              <tbody>
                {page.rows.map((r) => (
                  <tr key={r.label}>
                    <th scope="row" className={`${CELL} text-left font-medium text-fg-secondary`}>
                      {r.label}
                    </th>
                    <td className={`${CELL} bg-surface text-fg`}>{r.curlRunner}</td>
                    <td className={`${CELL} text-fg-secondary`}>{r.tool}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
          <p className="mt-3.5 mb-0 text-[13px] text-fg-tertiary">
            Checked {ALTERNATIVE_PAGES_CHECKED} against the sources below. {page.pricingNote} Spot
            something out of date?{' '}
            <a href={`${GITHUB_URL}/issues/new`} className={LINK}>
              Open an issue
            </a>
            .
          </p>
        </section>

        <section aria-labelledby="run-heading" className="mx-auto max-w-[1200px] px-6 py-20">
          <h2 id="run-heading" className={`${H2} mb-4`}>
            The same suite, locally and in CI
          </h2>
          <p className="mt-0 mb-10 max-w-2xl text-base leading-[1.6] text-fg-secondary">
            One file with two requests. The first logs in and keeps the token. The second sends it
            and checks the status and the response time. Run it with{' '}
            <code className="font-mono text-fg">curl-runner tests/orders.yaml</code>. The workflow
            runs it on every push.
          </p>
          <div className="grid grid-cols-[repeat(auto-fit,minmax(min(100%,480px),1fr))] gap-4">
            <CodePane filename={SUITE_FILENAME} copyText={SUITE_YAML}>
              <Yaml source={SUITE_YAML} />
            </CodePane>
            <CodePane filename={WORKFLOW_FILENAME} copyText={WORKFLOW_YAML}>
              <Yaml source={WORKFLOW_YAML} />
            </CodePane>
          </div>
          <p className="mt-6 mb-0 max-w-2xl text-sm leading-[1.6] text-fg-tertiary">
            <code className="font-mono text-fg">--strict-exit</code> fails the job when any
            validation fails. More in the{' '}
            <Link href="/docs/features/ci-integration" className={LINK}>
              CI/CD guide
            </Link>
            .
          </p>
          <h3 className="mt-12 mb-3 text-xl font-semibold tracking-[-0.015em] text-fg">
            In {page.tool}
          </h3>
          <p className="mt-0 mb-5 max-w-2xl text-sm leading-[1.6] text-fg-secondary">
            <Inline text={page.toolCi.intro} />
          </p>
          <div className="max-w-2xl">
            <Sample sample={page.toolCi.sample} />
          </div>
          <h3 className="mt-12 mb-3 text-xl font-semibold tracking-[-0.015em] text-fg">
            Parallel runs and retries
          </h3>
          <p className="mt-0 mb-5 max-w-2xl text-sm leading-[1.6] text-fg-secondary">
            Both are settings in the file. No flags to wire up in a script.
          </p>
          <div className="max-w-2xl">
            <CodePane filename="tests/smoke.yaml" copyText={PARALLEL_YAML}>
              <Yaml source={PARALLEL_YAML} />
            </CodePane>
          </div>
        </section>

        <section
          aria-labelledby="import-heading"
          className="mx-auto max-w-[1200px] border-t border-hairline px-6 py-20"
        >
          <h2 id="import-heading" className={`${H2} mb-4`}>
            {page.importSection.heading}
          </h2>
          <p className="mt-0 mb-8 max-w-2xl text-base leading-[1.6] text-fg-secondary">
            <Inline text={page.importSection.intro} />
          </p>
          {page.importSection.sample ? (
            <div className="mb-8 max-w-3xl">
              <Sample sample={page.importSection.sample} />
            </div>
          ) : null}
          <div className="max-w-2xl text-fg-secondary">
            <Bullets items={page.importSection.points} />
          </div>
        </section>

        <section
          aria-labelledby="tradeoffs-heading"
          className="mx-auto max-w-[1200px] border-t border-hairline px-6 py-20"
        >
          <h2 id="tradeoffs-heading" className={`${H2} mb-10`}>
            Honest trade-offs
          </h2>
          <div className="grid grid-cols-[repeat(auto-fit,minmax(min(100%,480px),1fr))] gap-4">
            <article className="rounded-[14px] border border-line p-7">
              <h3 className="m-0 mb-4 text-xl font-semibold tracking-[-0.015em] text-fg">
                Pick {page.tool} for
              </h3>
              <div className="text-fg-secondary">
                <Bullets items={page.betterThere} />
              </div>
            </article>
            <article className="rounded-[14px] border border-line p-7">
              <h3 className="m-0 mb-4 text-xl font-semibold tracking-[-0.015em] text-fg">
                Where curl-runner fits
              </h3>
              <div className="text-fg">
                <Bullets items={page.betterHere} />
              </div>
            </article>
          </div>
        </section>

        <section
          aria-labelledby="sources-heading"
          className="mx-auto max-w-[1200px] border-t border-hairline px-6 py-16"
        >
          <h2 id="sources-heading" className="m-0 mb-4 text-xl font-semibold text-fg">
            Sources
          </h2>
          <ul className="m-0 flex list-none flex-col gap-2 p-0 text-sm text-fg-secondary">
            {page.sources.map((s) => (
              <li key={s.url}>
                <a href={s.url} className={LINK} rel="noopener noreferrer">
                  {s.label}
                </a>
              </li>
            ))}
          </ul>
          <p className="mt-4 mb-0 text-[13px] text-fg-tertiary">
            Checked {ALTERNATIVE_PAGES_CHECKED}. curl-runner claims match version 2.14.0 and the{' '}
            <Link href="/docs" className={LINK}>
              docs
            </Link>
            .
          </p>
        </section>

        <section aria-label="Get started" className="border-t border-hairline">
          <div className="mx-auto flex max-w-[1200px] flex-col items-center gap-6 px-6 py-28 text-center">
            <h2 className="m-0 text-[clamp(34px,5vw,56px)] leading-[1.04] font-bold tracking-[-0.04em] text-fg">
              Try it on one endpoint.
            </h2>
            <p className="m-0 max-w-136 text-lg text-fg-secondary">
              Install, write a five-line YAML file, run it. Keep it if it earns its place.
            </p>
            <div className="flex flex-wrap justify-center gap-3">
              <ButtonLink href="/downloads" variant="primary" size="lg">
                Install curl-runner
              </ButtonLink>
              <ButtonLink href="/alternatives" variant="secondary" size="lg">
                All comparisons
              </ButtonLink>
            </div>
          </div>
        </section>
      </main>
    </>
  );
}
