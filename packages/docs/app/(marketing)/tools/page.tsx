import type { Metadata } from 'next';
import Link from 'next/link';
import { Eyebrow } from '@/components/site/Eyebrow';
import { SiteHeader } from '@/components/site/SiteHeader';
import { pageMetadata } from '@/lib/site';
import { TOOLS } from '@/lib/tools';

export const metadata: Metadata = pageMetadata({
  title: 'Free API testing tools',
  description:
    'Browser tools that turn curl commands and Postman collections into curl-runner YAML. They run on your machine and upload nothing.',
  path: '/tools',
});

export default function ToolsPage() {
  return (
    <>
      <SiteHeader />
      <main id="main-content">
        <section className="mx-auto max-w-[1200px] px-6 pt-24 pb-14">
          <Eyebrow>Tools</Eyebrow>
          <h1 className="mt-4 mb-0 max-w-[18ch] text-[clamp(40px,6vw,72px)] leading-[1.02] font-bold tracking-[-0.045em] text-fg">
            Free converters
          </h1>
          <p className="mt-6 mb-0 max-w-2xl text-[19px] leading-[1.6] text-fg-secondary">
            The CLI's converters, running in your browser. Nothing you paste is uploaded.
          </p>
        </section>
        <section aria-label="All tools" className="mx-auto max-w-[1200px] px-6 pb-24">
          <ul className="m-0 grid list-none grid-cols-[repeat(auto-fill,minmax(min(100%,340px),1fr))] gap-4 p-0">
            {TOOLS.map((t) => (
              <li key={t.href}>
                <Link
                  href={t.href}
                  className="flex h-full flex-col gap-2 rounded-[14px] border border-line p-6 no-underline transition-colors hover:border-fg-tertiary focus-visible:outline-2 focus-visible:outline-brand"
                >
                  <h2 className="m-0 text-lg font-semibold tracking-[-0.015em] text-fg">
                    {t.title}
                  </h2>
                  <p className="m-0 text-sm leading-[1.6] text-fg-secondary">{t.description}</p>
                </Link>
              </li>
            ))}
          </ul>
        </section>
      </main>
    </>
  );
}
