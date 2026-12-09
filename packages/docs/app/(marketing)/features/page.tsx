import type { Metadata } from 'next';
import Link from 'next/link';
import { ButtonLink } from '@/components/site/ButtonLink';
import { Eyebrow } from '@/components/site/Eyebrow';
import { SiteHeader } from '@/components/site/SiteHeader';
import { getAllFeatures } from '@/lib/features-data';
import { pageMetadata } from '@/lib/site';

export const metadata: Metadata = pageMetadata({
  title: 'Features',
  description:
    'Everything curl-runner does: parallel runs, response validation, retries, variables, CI output, watch mode, imports from Postman and OpenAPI, and more.',
  path: '/features',
});

export default function FeaturesPage() {
  const features = getAllFeatures();
  return (
    <>
      <SiteHeader active="features" />
      <main id="main-content">
        <section className="mx-auto max-w-[1200px] px-6 pt-24 pb-14">
          <Eyebrow>Features</Eyebrow>
          <h1 className="mt-4 mb-0 max-w-[18ch] text-[clamp(40px,6vw,72px)] leading-[1.02] font-bold tracking-[-0.045em] text-fg">
            API tests as YAML files in your repo.
          </h1>
          <p className="mt-6 mb-0 max-w-2xl text-[19px] leading-[1.6] text-fg-secondary">
            Each feature below has its own page with a runnable example. Every example passes{' '}
            <code className="font-mono text-[0.9em] text-fg">curl-runner validate --strict</code>.
          </p>
        </section>

        <section aria-label="All features" className="mx-auto max-w-[1200px] px-6 pb-24">
          <ul className="m-0 grid list-none grid-cols-[repeat(auto-fill,minmax(min(100%,340px),1fr))] gap-4 p-0">
            {features.map((f) => (
              <li key={f.slug}>
                <Link
                  href={`/features/${f.slug}`}
                  className="flex h-full flex-col gap-2 rounded-[14px] border border-line p-6 no-underline transition-colors hover:border-fg-tertiary focus-visible:outline-2 focus-visible:outline-brand"
                >
                  <h2 className="m-0 text-lg font-semibold tracking-[-0.015em] text-fg">
                    {f.title}
                    {f.preview ? (
                      <span className="ml-2 font-mono text-xs font-normal text-fg-tertiary">
                        PREVIEW
                      </span>
                    ) : null}
                  </h2>
                  <p className="m-0 text-sm leading-[1.6] text-fg-secondary">{f.headline}</p>
                </Link>
              </li>
            ))}
          </ul>
        </section>

        <section aria-label="Get started" className="border-t border-hairline">
          <div className="mx-auto flex max-w-[1200px] flex-col items-center gap-6 px-6 py-28 text-center">
            <h2 className="m-0 text-[clamp(34px,5vw,56px)] leading-[1.04] font-bold tracking-[-0.04em] text-fg">
              Try it on one endpoint.
            </h2>
            <div className="flex flex-wrap justify-center gap-3">
              <ButtonLink href="/docs/quick-start" variant="primary" size="lg">
                Quick start
              </ButtonLink>
              <ButtonLink href="/downloads" variant="secondary" size="lg">
                Install
              </ButtonLink>
            </div>
          </div>
        </section>
      </main>
    </>
  );
}
