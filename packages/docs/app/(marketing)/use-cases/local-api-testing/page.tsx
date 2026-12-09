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
import { pageMetadata } from '@/lib/site';
import { CI_PATH, LOCAL_DESCRIPTION, LOCAL_PATH, LOCAL_TITLE, LOCAL_YAML } from '@/lib/use-cases';

export const metadata: Metadata = pageMetadata({
  title: LOCAL_TITLE,
  description: LOCAL_DESCRIPTION,
  path: LOCAL_PATH,
});

export default function LocalApiTestingPage() {
  return (
    <UseCasePage
      eyebrow="Use case · Local API testing"
      title="Test your API on localhost with a YAML file."
      lead="Write the requests and the checks they must pass, point them at the server on your machine, and re-run on every save. No account and no app to open."
      closing={{
        title: 'Try it on one endpoint.',
        text: 'Install, write a five-line YAML file, run it. The same file runs in CI later.',
      }}
    >
      <Section id="write" heading="Write the test once">
        <P>
          Each request has a URL and an <Code>expect</Code> block. Status, response time and body
          fields are all checks. The{' '}
          <Code>
            {'$'}
            {'{BASE_URL:http://localhost:3000}'}
          </Code>{' '}
          default means the file hits your local server as it is. Set <Code>BASE_URL</Code> to aim
          it somewhere else.
        </P>
        <YamlBlock filename="tests/local.yaml" source={LOCAL_YAML} />
        <Shell filename="terminal" source={'curl-runner tests/local.yaml'} />
        <P>
          The run exits <Code>0</Code> when every check passes and <Code>1</Code> when one fails. A
          failed check prints what it expected and what it got, such as{' '}
          <Code>status: expected 200, got 404</Code>. By default the run stops at the first failure.
          Add <Code>--continue-on-error</Code> (<Code>-c</Code>) to run every request and see all
          the failures at once. With <Code>-c</Code> alone the exit code stays <Code>0</Code>, so
          leave it out of anything that has to fail a script. The <A href={CI_PATH}>CI page</A>{' '}
          covers the exit codes in full.
        </P>
        <P>
          More checks are in <A href="/docs/features/response-validation">response validation</A>.
          Secrets belong in a <Code>.env</Code> file, see{' '}
          <A href="/docs/features/env-files">environment files</A>.
        </P>
      </Section>

      <Section id="watch" heading="Re-run on every save">
        <P>
          Watch mode runs the file again whenever it changes. Keep it open in a split terminal while
          you build the endpoint.
        </P>
        <Shell
          filename="terminal"
          source={`curl-runner tests/local.yaml --watch

# see the curl command for each request without sending anything
curl-runner tests/local.yaml --dry-run`}
        />
        <P>
          <Code>--dry-run</Code> prints the curl command for each request and sends nothing. See{' '}
          <A href="/docs/features/watch-mode">watch mode</A> and{' '}
          <A href="/docs/features/dry-run">dry run</A>.
        </P>
      </Section>

      <Section id="start" heading="Start from what you already have">
        <P>
          Turn a curl command from your shell history into a file, then add the checks.{' '}
          <Code>validate</Code> reads the file without sending anything and flags typos in keys,
          URLs and methods.
        </P>
        <Shell
          filename="terminal"
          source={`curl-runner convert curl 'curl -H "Accept: application/json" http://localhost:3000/health'
curl-runner validate --strict tests/local.yaml`}
        />
        <P>
          The first command prints YAML with the method, URL and headers. You can also import from
          Postman and OpenAPI, see <A href="/docs/features/convert">convert</A>.
        </P>
      </Section>

      <Section id="ci" heading="Then run the same files in CI">
        <P>
          The tests you wrote on your machine are plain files in your repo. Moving them to a
          pipeline means installing the binary and choosing how strict the exit code should be.
        </P>
        <RelatedLinks
          links={[
            {
              href: CI_PATH,
              label: 'API testing in CI',
              hint: 'A GitHub Actions workflow and the exit codes.',
            },
            {
              href: '/docs/installation',
              label: 'Installation',
              hint: 'Script, Homebrew, npm, cargo or a binary.',
            },
            {
              href: '/docs/quick-start',
              label: 'Quick start',
              hint: 'Your first request in five minutes.',
            },
            {
              href: '/alternatives',
              label: 'Alternatives',
              hint: 'How it compares with Postman, curl and HTTPie.',
            },
          ]}
        />
      </Section>
    </UseCasePage>
  );
}
