import Link from 'next/link';
import type { ReactNode } from 'react';
import { ButtonLink } from '@/components/site/ButtonLink';
import { CodePane } from '@/components/site/CodePane';
import { Eyebrow } from '@/components/site/Eyebrow';
import { SiteHeader } from '@/components/site/SiteHeader';
import { Yaml } from '@/components/site/Yaml';

const H2 = 'm-0 text-[clamp(26px,3.4vw,36px)] leading-[1.15] font-bold tracking-[-0.03em] text-fg';

export const LINK_CLASS = 'text-fg underline underline-offset-2 hover:text-white';

export function A({ href, children }: { href: string; children: ReactNode }) {
  return (
    <Link href={href} className={LINK_CLASS}>
      {children}
    </Link>
  );
}

export function Code({ children }: { children: ReactNode }) {
  return (
    <code className="rounded bg-surface px-1.5 py-0.5 font-mono text-[0.92em] text-fg">
      {children}
    </code>
  );
}

export function P({ children }: { children: ReactNode }) {
  return <p className="m-0 max-w-160 text-[17px] leading-[1.65] text-fg-secondary">{children}</p>;
}

interface PageProps {
  eyebrow: string;
  title: string;
  lead: ReactNode;
  children: ReactNode;
  closing: { title: string; text: string };
}

/** Shared frame for the use-case pages: header, hero, sections and the closing call to action. */
export function UseCasePage({ eyebrow, title, lead, children, closing }: PageProps) {
  return (
    <>
      <SiteHeader />
      <main id="main-content">
        <section className="mx-auto max-w-[1200px] px-6 pt-24 pb-10">
          <Eyebrow>{eyebrow}</Eyebrow>
          <h1 className="mt-4 mb-0 max-w-[20ch] text-[clamp(38px,5.6vw,64px)] leading-[1.03] font-bold tracking-[-0.045em] text-fg">
            {title}
          </h1>
          <p className="mt-6 mb-0 max-w-2xl text-[19px] leading-[1.6] text-fg-secondary">{lead}</p>
          <div className="mt-8 flex flex-wrap gap-3">
            <ButtonLink href="/docs/quick-start" variant="primary" size="lg">
              Quick start
            </ButtonLink>
            <ButtonLink href="/downloads" variant="secondary" size="lg">
              Install curl-runner
            </ButtonLink>
          </div>
        </section>

        <div className="mx-auto flex max-w-[1200px] flex-col gap-16 px-6 pt-10 pb-24">
          {children}
        </div>

        <section aria-label="Get started" className="border-t border-hairline">
          <div className="mx-auto flex max-w-[1200px] flex-col items-center gap-6 px-6 py-24 text-center">
            <h2 className="m-0 text-[clamp(30px,4.4vw,48px)] leading-[1.05] font-bold tracking-[-0.04em] text-fg">
              {closing.title}
            </h2>
            <p className="m-0 max-w-136 text-lg text-fg-secondary">{closing.text}</p>
            <div className="flex flex-wrap justify-center gap-3">
              <ButtonLink href="/docs/installation" variant="primary" size="lg">
                Installation guide
              </ButtonLink>
              <ButtonLink href="/docs/use-cases" variant="secondary" size="lg">
                More use cases
              </ButtonLink>
            </div>
          </div>
        </section>
      </main>
    </>
  );
}

export function Section({
  id,
  heading,
  children,
}: {
  id: string;
  heading: string;
  children: ReactNode;
}) {
  return (
    <section aria-labelledby={id} className="flex min-w-0 flex-col gap-5">
      <h2 id={id} className={H2}>
        {heading}
      </h2>
      {children}
    </section>
  );
}

export function YamlBlock({ filename, source }: { filename: string; source: string }) {
  return (
    <div className="max-w-[860px]">
      <CodePane filename={filename} copyText={source.trim()}>
        <Yaml source={source} />
      </CodePane>
    </div>
  );
}

/** A shell snippet. Plain text on purpose: no client script, no highlighter. */
export function Shell({ filename, source }: { filename: string; source: string }) {
  return (
    <div className="max-w-[860px]">
      <CodePane filename={filename} copyText={source.trim()}>
        <pre
          // biome-ignore lint/a11y/noNoninteractiveTabindex: keyboard-scrollable region
          tabIndex={0}
          className="m-0 overflow-x-auto px-[22px] py-5 font-mono text-[13.5px] leading-[1.75] text-fg focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-brand"
        >
          <code>{source.trim()}</code>
        </pre>
      </CodePane>
    </div>
  );
}

export function RelatedLinks({
  links,
}: {
  links: { href: string; label: string; hint: string }[];
}) {
  return (
    <nav aria-label="Related pages">
      <ul className="m-0 grid list-none grid-cols-[repeat(auto-fit,minmax(min(100%,260px),1fr))] gap-4 p-0">
        {links.map((l) => (
          <li key={l.href}>
            <Link
              href={l.href}
              className="flex h-full flex-col gap-1.5 rounded-xl border border-line p-[22px] transition-colors hover:bg-hover focus-visible:outline-2 focus-visible:outline-brand"
            >
              <span className="text-[17px] font-semibold text-fg">{l.label}</span>
              <span className="text-sm text-fg-secondary">{l.hint}</span>
            </Link>
          </li>
        ))}
      </ul>
    </nav>
  );
}
