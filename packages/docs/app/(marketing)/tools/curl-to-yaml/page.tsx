import type { Metadata } from 'next';
import { CurlToYamlTool } from '@/components/tools/CurlToYamlTool';
import { InlineLink, ToolPage } from '@/components/tools/ToolPage';
import { pageMetadata } from '@/lib/site';

export const metadata: Metadata = pageMetadata({
  title: 'curl to YAML converter',
  description:
    'Paste a curl command and get a curl-runner YAML test: method, URL, headers, auth and JSON body. Runs in your browser, nothing is uploaded.',
  path: '/tools/curl-to-yaml',
});

const CODE = 'font-mono text-[0.92em] text-fg';

export default function CurlToYamlPage() {
  return (
    <ToolPage
      eyebrow="Free tool"
      title="Convert a curl command to YAML"
      lead={
        <p className="m-0">
          Paste a curl command, or a script with several. You get a request file that curl-runner
          runs and checks in CI. Headers, basic and bearer auth, query strings, form fields and JSON
          bodies all carry over.
        </p>
      }
      tool={<CurlToYamlTool />}
      next={
        <ol className="m-0 flex list-decimal flex-col gap-3 pl-5">
          <li>
            Save the YAML as <code className={CODE}>test.yaml</code>.
          </li>
          <li>
            Add what the response should look like, for example{' '}
            <code className={CODE}>expect: {'{ status: 200 }'}</code>. See{' '}
            <InlineLink href="/docs/features/response-validation">response validation</InlineLink>.
          </li>
          <li>
            Run <code className={CODE}>curl-runner test.yaml</code>. It exits non-zero when a check
            fails, so the same file works as a CI step.
          </li>
        </ol>
      }
      faq={[
        {
          q: 'Is this the same converter as the CLI?',
          a: (
            <>
              Yes. It is <code className={CODE}>curl-runner convert curl</code>, compiled to
              WebAssembly, and the version under the output says which release. Read more in{' '}
              <InlineLink href="/docs/features/convert">Convert</InlineLink>.
            </>
          ),
        },
        {
          q: 'Does my command leave the browser?',
          a: 'No. The conversion runs on your machine and the page sends nothing. Tokens in the command stay where they are, so swap them for variables before you commit the file.',
        },
        {
          q: 'What carries over, and what gets dropped?',
          a: (
            <>
              Besides headers, auth and bodies, flags like <code className={CODE}>-L</code>,{' '}
              <code className={CODE}>-k</code>, <code className={CODE}>--proxy</code> and{' '}
              <code className={CODE}>-o</code> map to their YAML fields. Terminal flags such as{' '}
              <code className={CODE}>-s</code> and <code className={CODE}>-v</code> are dropped.
              Some flags come back as a warning under the YAML, such as{' '}
              <code className={CODE}>--compressed</code>, which has no YAML field, or{' '}
              <code className={CODE}>-b</code>, which becomes a Cookie header.
            </>
          ),
        },
        {
          q: 'Can I convert several commands at once?',
          a: (
            <>
              Paste a script with one curl command per line, or lines joined with a trailing{' '}
              <code className={CODE}>\</code>. Each command becomes one entry under{' '}
              <code className={CODE}>requests</code>. For a file on disk, run{' '}
              <code className={CODE}>curl-runner convert file script.sh</code>.
            </>
          ),
        },
      ]}
    />
  );
}
