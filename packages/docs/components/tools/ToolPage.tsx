import Link from 'next/link';
import type { ReactNode } from 'react';
import { ButtonLink } from '@/components/site/ButtonLink';
import { Eyebrow } from '@/components/site/Eyebrow';
import { InstallTabs } from '@/components/site/InstallTabs';
import { SiteHeader } from '@/components/site/SiteHeader';

export const H2 =
  'm-0 text-[clamp(26px,3vw,34px)] leading-[1.15] font-bold tracking-[-0.03em] text-fg';

interface ToolPageProps {
  eyebrow: string;
  title: string;
  lead: ReactNode;
  tool: ReactNode;
  /** "Run it" steps, after the tool. */
  next: ReactNode;
  /** Questions people ask about this tool. */
  faq: { q: string; a: ReactNode }[];
}

/** The frame shared by the /tools pages. */
export function ToolPage({ eyebrow, title, lead, tool, next, faq }: ToolPageProps) {
  return (
    <>
      <SiteHeader />
      <main id="main-content">
        <section className="mx-auto max-w-[1200px] px-6 pt-20 pb-10">
          <Eyebrow>{eyebrow}</Eyebrow>
          <h1 className="mt-4 mb-0 max-w-[22ch] text-[clamp(36px,5vw,60px)] leading-[1.04] font-bold tracking-[-0.045em] text-fg">
            {title}
          </h1>
          <div className="mt-5 mb-0 max-w-2xl text-[18px] leading-[1.6] text-fg-secondary">
            {lead}
          </div>
          <p className="mt-4 mb-0 max-w-2xl text-sm text-fg-tertiary">
            Runs in your browser. What you paste or open is never uploaded, logged or stored.
          </p>
        </section>

        <section aria-label="Converter" className="mx-auto max-w-[1200px] px-6 pb-16">
          {tool}
        </section>

        <section aria-labelledby="run-heading" className="mx-auto max-w-[1200px] px-6 pb-16">
          <h2 id="run-heading" className={`${H2} mb-6`}>
            Run it
          </h2>
          <div className="max-w-3xl text-[16px] leading-[1.7] text-fg-secondary">{next}</div>
          <div className="mt-8 max-w-3xl">
            <InstallTabs
              methods={['curl', 'powershell', 'brew', 'npm']}
              defaultId="curl"
              showNote
            />
          </div>
        </section>

        <section aria-labelledby="faq-heading" className="mx-auto max-w-[1200px] px-6 pb-24">
          <h2 id="faq-heading" className={`${H2} mb-6`}>
            Questions
          </h2>
          <dl className="m-0 max-w-3xl border-t border-hairline">
            {faq.map((item) => (
              <div key={item.q} className="border-b border-hairline py-5">
                <dt className="font-semibold text-fg">{item.q}</dt>
                <dd className="m-0 mt-2 text-[15px] leading-[1.7] text-fg-secondary">{item.a}</dd>
              </div>
            ))}
          </dl>
          <div className="mt-10 flex flex-wrap gap-3">
            <ButtonLink href="/docs/quick-start" variant="primary" size="lg">
              Quick start
            </ButtonLink>
            <ButtonLink href="/tools" variant="secondary" size="lg">
              All tools
            </ButtonLink>
          </div>
        </section>
      </main>
    </>
  );
}

export function InlineLink({ href, children }: { href: string; children: ReactNode }) {
  return (
    <Link href={href} className="text-fg underline underline-offset-2 hover:text-white">
      {children}
    </Link>
  );
}
