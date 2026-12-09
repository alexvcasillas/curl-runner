import type { Metadata } from 'next';
import {
  A,
  Code,
  P,
  RelatedLinks,
  Section,
  Shell,
  UseCasePage,
  YamlBlock,
} from '@/components/site/UseCase';
import { INSTALL_METHODS } from '@/lib/install-methods';
import { pageMetadata } from '@/lib/site';
import {
  CI_DESCRIPTION,
  CI_EXIT_ROWS,
  CI_OTHER_EXITS,
  CI_PATH,
  CI_SETTINGS_YAML,
  CI_TITLE,
  CI_WORKFLOW,
  CI_YAML,
  LOCAL_PATH,
  PINNED_CLI_VERSION,
} from '@/lib/use-cases';

export const metadata: Metadata = pageMetadata({
  title: CI_TITLE,
  description: CI_DESCRIPTION,
  path: CI_PATH,
});

const CELL = 'border-b border-hairline px-5 py-4 align-top';
const NPM = INSTALL_METHODS.find((m) => m.id === 'npm');

export default function CiApiTestingPage() {
  return (
    <UseCasePage
      eyebrow="Use case · API testing in CI"
      title="API tests that fail the build."
      lead="curl-runner is one native binary. Install it in the job, run your YAML files, and the step exits 1 when a check fails. Results can be saved as JSON for the build to keep."
      closing={{
        title: 'Add it to one pipeline.',
        text: 'Copy the workflow, point BASE_URL at staging, and let the exit code decide.',
      }}
    >
      <Section id="install" heading="Install it in the job">
        <P>
          On GitHub Actions the simplest install is npm. The package ships the native binary for the
          runner, and Node is only the delivery method. Pin a version so a new release never changes
          a run you did not touch.
        </P>
        <Shell
          filename="terminal"
          source={`${NPM?.command ?? 'npm i -g @curl-runner/cli'}@${PINNED_CLI_VERSION}`}
        />
        <P>
          Prefer a script, Homebrew or cargo? See <A href="/downloads">downloads</A> and the{' '}
          <A href="/docs/installation">installation guide</A>.
        </P>
      </Section>

      <Section id="tests" heading="Write a test that reads its target from the environment">
        <P>
          Keep the URL out of the file. The workflow sets <Code>BASE_URL</Code> and{' '}
          <Code>API_TOKEN</Code>, so the same file can run against staging, a preview deploy or your
          laptop. If <Code>BASE_URL</Code> is not set, the request fails with{' '}
          <Code>Invalid URL</Code> and the run exits <Code>1</Code>, so a missing variable never
          passes by accident.
        </P>
        <YamlBlock filename="tests/api.yaml" source={CI_YAML} />
        <P>
          The same file works locally, see <A href={LOCAL_PATH}>local API testing</A>.
        </P>
      </Section>

      <Section id="workflow" heading="GitHub Actions workflow">
        <P>
          This workflow installs the CLI, validates every YAML file, runs the tests and uploads the
          JSON results even when the run fails. Store the token as a repository secret.
        </P>
        <YamlBlock filename=".github/workflows/api-tests.yml" source={CI_WORKFLOW} />
        <P>
          <Code>--output results.json</Code> writes the run as JSON, with secrets redacted. GitLab
          CI, Jenkins and CircleCI examples are in the{' '}
          <A href="/docs/features/ci-integration">CI/CD integration docs</A>.
        </P>
      </Section>

      <Section id="exit-codes" heading="When the run exits non-zero">
        <P>
          Exit code <Code>0</Code> means success and <Code>1</Code> means failure. What counts as a
          failure depends on the flags. These rows come from one file with three requests, where one
          request fails.
        </P>
        <div
          className="max-w-[1000px] overflow-x-auto rounded-[14px] border border-line focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-brand"
          // biome-ignore lint/a11y/noNoninteractiveTabindex: keyboard-scrollable region
          tabIndex={0}
          role="region"
          aria-label="Exit codes"
        >
          <table className="w-full min-w-[720px] border-collapse text-sm">
            <thead>
              <tr className="text-left">
                <th scope="col" className="border-b border-line px-5 py-4 font-semibold text-fg">
                  Command
                </th>
                <th scope="col" className="border-b border-line px-5 py-4 font-semibold text-fg">
                  Exit
                </th>
                <th scope="col" className="border-b border-line px-5 py-4 font-semibold text-fg">
                  What happens
                </th>
              </tr>
            </thead>
            <tbody>
              {CI_EXIT_ROWS.map((r) => (
                <tr key={r.command}>
                  <th
                    scope="row"
                    className={`${CELL} text-left font-mono text-[13px] font-normal text-fg`}
                  >
                    {r.command}
                  </th>
                  <td className={`${CELL} font-mono text-fg`}>{r.exit}</td>
                  <td className={`${CELL} text-fg-secondary`}>{r.note}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
        <P>
          So <Code>--continue-on-error</Code> decides whether the run goes on after a failure, and{' '}
          <Code>--strict-exit</Code> decides whether the exit code reports it. In CI you usually
          want both: see every failure, then fail the step.
        </P>
        <P>
          <Code>--fail-on &lt;count&gt;</Code> and <Code>--fail-on-percentage &lt;pct&gt;</Code>{' '}
          tolerate a known amount of noise, such as one flaky endpoint, and fail only above the
          limit. You can set all of these in the file instead of the command line, or with{' '}
          <Code>CURL_RUNNER_STRICT_EXIT</Code>, <Code>CURL_RUNNER_FAIL_ON</Code> and{' '}
          <Code>CURL_RUNNER_FAIL_ON_PERCENTAGE</Code>.
        </P>
        <YamlBlock filename="tests/api.yaml" source={CI_SETTINGS_YAML} />
        <P>
          A host that refuses the connection counts as a failed request too, so{' '}
          <Code>--continue-on-error</Code> alone exits <Code>0</Code> for it. These problems are
          different. They exit <Code>1</Code> even with <Code>--continue-on-error</Code>.
        </P>
        <ul className="m-0 flex max-w-160 list-disc flex-col gap-2 pl-5 text-[17px] leading-[1.65] text-fg-secondary">
          {CI_OTHER_EXITS.map((line) => (
            <li key={line}>{line}</li>
          ))}
        </ul>
        <P>
          Flaky network? Add <Code>--retries 3</Code>, see{' '}
          <A href="/docs/features/retry-mechanism">retry mechanism</A>. Run{' '}
          <Code>curl-runner validate --strict</Code> before the tests, as the workflow does. It
          exits <Code>1</Code> on any warning or error. With <Code>--snapshot --ci-snapshot</Code>,
          a missing snapshot also exits <Code>1</Code>, see{' '}
          <A href="/docs/features/snapshots">snapshots</A>.
        </P>
      </Section>

      <Section id="next" heading="Keep going">
        <RelatedLinks
          links={[
            {
              href: '/docs/features/ci-integration',
              label: 'CI/CD integration docs',
              hint: 'Every flag, plus GitLab CI, Jenkins and CircleCI.',
            },
            {
              href: LOCAL_PATH,
              label: 'Local API testing',
              hint: 'Write and debug the same files on your machine.',
            },
            {
              href: '/features/ci-integration',
              label: 'CI integration feature',
              hint: 'The short version, with a sample file.',
            },
            {
              href: '/downloads',
              label: 'Downloads',
              hint: 'Every install method and release.',
            },
          ]}
        />
      </Section>
    </UseCasePage>
  );
}
