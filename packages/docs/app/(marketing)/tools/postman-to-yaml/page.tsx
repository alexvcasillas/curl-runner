import type { Metadata } from 'next';
import { PostmanToYamlTool } from '@/components/tools/PostmanToYamlTool';
import { InlineLink, ToolPage } from '@/components/tools/ToolPage';
import { pageMetadata } from '@/lib/site';

export const metadata: Metadata = pageMetadata({
  title: 'Postman collection to YAML converter',
  description:
    'Convert a Postman collection (v2.0 or v2.1) to curl-runner YAML files and a .env, in your browser. Secrets never leave your machine.',
  path: '/tools/postman-to-yaml',
});

const CODE = 'font-mono text-[0.92em] text-fg';

export default function PostmanToYamlPage() {
  return (
    <ToolPage
      eyebrow="Free tool"
      title="Convert a Postman collection to YAML"
      lead={
        <p className="m-0">
          Open a collection export and get one YAML file per request, a folder per Postman folder,
          and a <code className={CODE}>.env</code> with the collection's variables. Download it all
          as a .zip and commit it next to your code.
        </p>
      }
      tool={<PostmanToYamlTool />}
      next={
        <ol className="m-0 flex list-decimal flex-col gap-3 pl-5">
          <li>Unzip the download in your repo.</li>
          <li>
            Set each secret the report lists in <code className={CODE}>.env.local</code>. The{' '}
            <code className={CODE}>.env</code> only has placeholders for them.
          </li>
          <li>
            Run <code className={CODE}>curl-runner</code> from inside the folder, so it loads its{' '}
            <code className={CODE}>.env</code>.
          </li>
        </ol>
      }
      faq={[
        {
          q: 'Which collections work?',
          a: 'Postman Collection v2.0 and v2.1 JSON exports. In Postman, use Export on the collection and pick v2.1. Environment files are not imported: copy their values into .env.local.',
        },
        {
          q: 'Is my collection uploaded?',
          a: 'No. The importer runs in your browser as WebAssembly. Credentials in auth, headers and query params move to secret variables, and their values stay out of the files and the .env. A secret typed into a raw JSON body is kept as written, so check bodies before you commit.',
        },
        {
          q: 'What is not converted?',
          a: (
            <>
              Pre-request and test scripts, auth types other than basic, bearer and API key, binary
              bodies, saved examples and most dynamic variables. Each one shows up under "Needs your
              attention" with the request it came from. The full list is in{' '}
              <InlineLink href="/docs/features/postman-import">Postman Import</InlineLink>.
            </>
          ),
        },
        {
          q: 'Is this the same importer as the CLI?',
          a: (
            <>
              Yes. It is <code className={CODE}>curl-runner convert postman</code> compiled to
              WebAssembly, and the files match what the CLI writes. The studio app imports the same
              way.
            </>
          ),
        },
      ]}
    />
  );
}
