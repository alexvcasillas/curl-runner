import { COMPARISON_ROWS } from '@/lib/alternatives';

/** When the competitor claims on the per-tool pages were last checked against official sources. */
export const ALTERNATIVE_PAGES_CHECKED = '2026-12-09';

export type AlternativeSlug = 'postman' | 'insomnia' | 'bruno' | 'curl';

export interface PageRow {
  label: string;
  curlRunner: string;
  tool: string;
}

export interface CodeSample {
  filename: string;
  /** Highlighted as YAML when `lang` is `yaml`, shown as plain text otherwise. */
  lang: 'yaml' | 'text';
  code: string;
}

export interface SourceLink {
  label: string;
  url: string;
}

export interface AlternativePage {
  slug: AlternativeSlug;
  /** Display name of the other tool. */
  tool: string;
  metaTitle: string;
  description: string;
  h1: string;
  intro: string;
  rows: readonly PageRow[];
  pricingNote: string;
  /** The same suite in the tool's CI command. */
  toolCi: { intro: string; sample: CodeSample };
  importSection: {
    heading: string;
    intro: string;
    sample?: CodeSample;
    points: readonly string[];
  };
  betterThere: readonly string[];
  betterHere: readonly string[];
  sources: readonly SourceLink[];
}

/** One suite used on every page: log in, keep the token, call an endpoint with it. */
export const SUITE_YAML = `global:
  variables:
    BASE_URL: https://api.example.com
requests:
  - name: Log in
    url: \${BASE_URL}/login
    method: POST
    headers:
      Content-Type: application/json
    body:
      email: ci@example.com
      password: \${API_PASSWORD}
    expect:
      status: 200
    store:
      token: body.token

  - name: List orders
    url: \${BASE_URL}/orders
    headers:
      Authorization: Bearer \${store.token}
    expect:
      status: 200
      responseTime: "< 800"
`;

export const WORKFLOW_YAML = `name: API tests
on: [push, pull_request]

jobs:
  api:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - run: npm install -g @curl-runner/cli
      - run: curl-runner validate --strict tests/
      - run: curl-runner tests/ --strict-exit
        env:
          API_PASSWORD: \${{ secrets.API_PASSWORD }}
`;

export const PARALLEL_YAML = `global:
  execution: parallel
  variables:
    BASE_URL: https://api.example.com
requests:
  - name: Health
    url: \${BASE_URL}/health
    expect:
      status: 200
  - name: Orders
    url: \${BASE_URL}/orders
    retry:
      count: 2
      delay: 500
    expect:
      status: 200
`;

export const SUITE_FILENAME = 'tests/orders.yaml';
export const WORKFLOW_FILENAME = '.github/workflows/api-tests.yml';

function shared(slug: 'postman' | 'insomnia' | 'curl'): PageRow[] {
  return COMPARISON_ROWS.filter((r) => r.label !== 'Primary interface').map((r) => ({
    label: r.label,
    curlRunner: r.curlRunner,
    tool: r[slug],
  }));
}

const CURL_RUNNER_PRICE =
  'Free. The CLI and the macOS app are MIT. Optional Cloud: Free for up to 3 members, Team $10 per member per month';

export const ALTERNATIVE_PAGES: readonly AlternativePage[] = [
  {
    slug: 'postman',
    tool: 'Postman',
    metaTitle: 'curl-runner vs Postman: features, pricing, CI and import',
    description:
      'curl-runner vs Postman, checked against Postman docs and pricing. YAML test files and one binary in CI versus a GUI platform, plus how to import a collection.',
    h1: 'curl-runner vs Postman',
    intro:
      'Postman is a GUI platform for exploring, sharing and documenting APIs. curl-runner runs API suites written as YAML files that live in your repo. Here is how they compare on features, price and CI, how to move a collection over, and where Postman is the better pick.',
    rows: [
      {
        label: 'Primary interface',
        curlRunner: 'CLI, plus a macOS app (preview)',
        tool: 'Desktop and web app, plus the Postman CLI',
      },
      ...shared('postman'),
      {
        label: 'Price',
        curlRunner: CURL_RUNNER_PRICE,
        tool: 'Free $0, Solo $9, Team $19 per user per month billed annually, Enterprise by quote',
      },
    ],
    pricingNote:
      'Prices are in USD, as listed on each vendor page on the checked date. Plans change, so confirm before you buy.',
    toolCi: {
      intro:
        'Postman runs a collection from the Postman CLI. A run that only prints to the terminal needs no key. Sending results to Postman needs `postman login`, `--postman-api-key` or the `POSTMAN_API_KEY` variable.',
      sample: {
        filename: 'Postman CLI',
        lang: 'text',
        code: 'postman collection run collection.json',
      },
    },
    importSection: {
      heading: 'Move a Postman collection over',
      intro:
        'Export the collection from Postman as Collection v2.1, then convert it. You get one YAML file per request, a folder per Postman folder and a `.env` with the collection variables. Secret values never land in a file, and an existing file is never overwritten.',
      sample: {
        filename: 'Terminal',
        lang: 'text',
        code: 'curl-runner convert postman example-api.postman_collection.json -o tests/api\ncd tests/api\ncurl-runner validate --strict .\ncurl-runner --all',
      },
      points: [
        'In the macOS app (preview), press Cmd+I and pick the Postman collection tab. A preview lists what you will get before anything is written, and secrets go to the Keychain.',
        'Not translated: pre-request and test scripts, OAuth 2.0 and Digest auth, binary bodies, saved examples and Postman environment files. The report lists each one with its request. Rewrite script checks as `expect` blocks.',
      ],
    },
    betterThere: [
      'Exploring an API by hand in a GUI, with a web app and no install.',
      'Shared workspaces, mock servers, monitors and published API docs.',
      'JavaScript pre-request and test scripts. curl-runner has no scripting and translates none on import.',
    ],
    betterHere: [
      'Suites reviewed in pull requests as plain YAML, one file per request.',
      'CI from one native binary, with no export step and no account.',
      '`validate --strict` to catch a typo in a file before it reaches CI.',
      'Parallel runs, retries and chaining in the file itself.',
      'MIT licensed, so the CLI and the app are free to use.',
    ],
    sources: [
      { label: 'Postman pricing', url: 'https://www.postman.com/pricing/' },
      {
        label: 'Postman CLI: run a collection',
        url: 'https://learning.postman.com/docs/postman-cli/postman-cli-run-collection/',
      },
      {
        label: 'Collection runs',
        url: 'https://learning.postman.com/docs/collections/running-collections/intro-to-collection-runs/',
      },
      { label: 'Newman on GitHub', url: 'https://github.com/postmanlabs/newman' },
    ],
  },
  {
    slug: 'insomnia',
    tool: 'Insomnia',
    metaTitle: 'curl-runner vs Insomnia: features, pricing, CI and import',
    description:
      'curl-runner vs Insomnia, checked against Insomnia docs and pricing. YAML files and one binary in CI versus a desktop API client with the inso CLI.',
    h1: 'curl-runner vs Insomnia',
    intro:
      'Insomnia is an open source desktop API client for REST, GraphQL, WebSockets, SSE and gRPC. curl-runner runs HTTP suites from YAML files in your repo. Here is how they compare, how the same suite runs in CI, and when Insomnia is the better choice.',
    rows: [
      {
        label: 'Primary interface',
        curlRunner: 'CLI, plus a macOS app (preview)',
        tool: 'Desktop app, plus the inso CLI',
      },
      ...shared('insomnia'),
      {
        label: 'Where data lives',
        curlRunner: 'Plain YAML files in your repo',
        tool: 'Local Vault, Git Sync or Cloud Sync',
      },
      {
        label: 'Protocols',
        curlRunner: 'HTTP requests',
        tool: 'REST, GraphQL, WebSockets, SSE and gRPC',
      },
      {
        label: 'Price',
        curlRunner: CURL_RUNNER_PRICE,
        tool: 'Essentials $0, Pro $12 per user per month, Enterprise $45 per user per month',
      },
    ],
    pricingNote:
      'Prices are in USD, as listed on each vendor page on the checked date. Plans change, so confirm before you buy. The inso CLI is listed on the free Essentials plan.',
    toolCi: {
      intro:
        'Insomnia runs tests from the inso CLI. It reads your Insomnia data from the `.insomnia` directory in the working directory, or from the app data directory.',
      sample: {
        filename: 'inso CLI',
        lang: 'text',
        code: 'inso run test "Orders API" --env "CI"',
      },
    },
    importSection: {
      heading: 'Bring your requests over',
      intro:
        'curl-runner has no Insomnia importer. If you designed the API in Insomnia from an OpenAPI spec, import that spec. For a single request, convert it from a curl command.',
      sample: {
        filename: 'Terminal',
        lang: 'text',
        code: 'curl-runner convert openapi orders.yaml\ncurl-runner convert curl "curl https://api.example.com/orders"',
      },
      points: [
        'Insomnia collections and test suites are not read directly, so you rewrite checks as `expect` blocks.',
        'curl-runner reads OpenAPI 3.0, OpenAPI 3.1 and Swagger 2.0, as JSON or YAML, and writes one file per operation with a check on the documented success status.',
      ],
    },
    betterThere: [
      'GraphQL, WebSocket, SSE and gRPC clients. curl-runner sends HTTP requests only.',
      'Design-first work with specs and custom linting rules.',
      'Git Sync, a Local Vault and an end-to-end encrypted Cloud Sync, chosen per project.',
      'Mock servers, and a desktop app that runs beyond macOS.',
    ],
    betterHere: [
      'Everything is a YAML file that diffs cleanly in a pull request.',
      'One native binary on any runner.',
      'Parallel runs built in. Insomnia documents none.',
      'A strict validator for your files before you run them.',
    ],
    sources: [
      { label: 'Insomnia on GitHub', url: 'https://github.com/Kong/insomnia' },
      { label: 'Insomnia pricing', url: 'https://insomnia.rest/pricing' },
      { label: 'inso CLI', url: 'https://developer.konghq.com/inso-cli/' },
      { label: 'Import and export', url: 'https://developer.konghq.com/insomnia/import-export/' },
    ],
  },
  {
    slug: 'bruno',
    tool: 'Bruno',
    metaTitle: 'curl-runner vs Bruno: features, pricing, CI and import',
    description:
      'curl-runner vs Bruno, checked against Bruno docs and pricing. Two git-friendly, file-based API clients compared on CI, import, price and trade-offs.',
    h1: 'curl-runner vs Bruno',
    intro:
      'Bruno is the closest of the tools here. It also keeps your collections as files in a folder, so Git works for both. The difference is where each starts: Bruno from a desktop client, curl-runner from the command line.',
    rows: [
      {
        label: 'Primary interface',
        curlRunner: 'CLI, plus a macOS app (preview)',
        tool: 'Desktop app, plus the bru CLI',
      },
      {
        label: 'Where data lives',
        curlRunner: 'YAML files in your repo',
        tool: 'Files in a folder on your filesystem',
      },
      {
        label: 'Headless / CI',
        curlRunner: 'Native, one binary',
        tool: 'The bru CLI (npm package @usebruno/cli), with JSON, JUnit and HTML reports',
      },
      {
        label: 'Install',
        curlRunner: 'One native binary. No Node.js needed',
        tool: 'npm install -g @usebruno/cli',
      },
      {
        label: 'Import from Postman / OpenAPI / curl',
        curlRunner: 'Postman collections, OpenAPI/Swagger specs and curl (CLI and app)',
        tool: 'Postman collections, OpenAPI specs and WSDL files',
      },
      {
        label: 'Open source',
        curlRunner: 'Yes, MIT (CLI and app)',
        tool: 'Yes, MIT. Paid plans add features',
      },
      {
        label: 'Price',
        curlRunner: CURL_RUNNER_PRICE,
        tool: 'Open Source $0, Pro $6, Ultimate $11 per user per month, billed annually',
      },
    ],
    pricingNote:
      'Prices are in USD, as listed on each vendor page on the checked date. Plans change, so confirm before you buy. The collection runner is listed as unlimited on every Bruno plan.',
    toolCi: {
      intro:
        'Bruno runs collections from the `bru` CLI, which also lists Docker and GitHub Actions as places to run them.',
      sample: {
        filename: 'Bruno CLI',
        lang: 'text',
        code: 'npm install -g @usebruno/cli\nbru run',
      },
    },
    importSection: {
      heading: 'Moving between them',
      intro:
        'Bruno imports Postman collections and OpenAPI specs, so a team can start in either tool. curl-runner reads the same sources, and its CLI import never writes a secret into a file.',
      sample: {
        filename: 'Terminal',
        lang: 'text',
        code: 'curl-runner convert postman example-api.postman_collection.json\ncurl-runner convert openapi orders.yaml',
      },
      points: [
        'There is no converter between Bruno collections and curl-runner files. Export from the source of truth, such as an OpenAPI spec, and import that.',
      ],
    },
    betterThere: [
      'A desktop client first, for exploring an API before you write a test.',
      'Scripting, and a team plan with private Git providers and a support SLA.',
    ],
    betterHere: [
      'A single native binary in CI, with no Node.js to install.',
      'Parallel runs, retries and chaining configured in the YAML file.',
      '`curl-runner validate --strict` to check files before a run.',
      'Snapshot testing and response diffing built into the CLI.',
    ],
    sources: [
      { label: 'Bruno on GitHub', url: 'https://github.com/usebruno/bruno' },
      { label: 'Bruno pricing', url: 'https://www.usebruno.com/pricing' },
      { label: 'Bruno CLI overview', url: 'https://docs.usebruno.com/bru-cli/overview' },
      {
        label: 'Migrating from Postman',
        url: 'https://docs.usebruno.com/get-started/import-export-data/postman-migration',
      },
    ],
  },
  {
    slug: 'curl',
    tool: 'curl',
    metaTitle: 'curl-runner vs curl: when a script is enough and when it is not',
    description:
      'curl-runner vs plain curl. curl-runner runs on libcurl and adds assertions, variables, retries and reports. See the same check both ways and how to convert a command.',
    h1: 'curl-runner vs curl',
    intro:
      'curl-runner is not a replacement for curl. It runs on libcurl and adds what a script of curl commands ends up reimplementing: assertions, variables, chaining, retries and a report. For a single request, plain curl is the better tool.',
    rows: [
      {
        label: 'Primary interface',
        curlRunner: 'CLI, plus a macOS app (preview)',
        tool: 'CLI',
      },
      ...shared('curl'),
      {
        label: 'Retries',
        curlRunner: 'Per request, with a delay, in the file',
        tool: '--retry for transient errors',
      },
      {
        label: 'Install',
        curlRunner: 'One native binary, with libcurl linked statically',
        tool: 'Already on most systems',
      },
    ],
    pricingNote:
      'Both tools are free. curl-runner is MIT. The curl rows were checked against the curl man page.',
    toolCi: {
      intro:
        'With curl you check the status in shell. `--fail-with-body` makes curl exit with code 22 on an HTTP error and still print the body.',
      sample: {
        filename: 'api-tests.sh',
        lang: 'text',
        code: 'set -eu\ncurl -sS --fail-with-body -X POST "$BASE_URL/login" \\\n  -H "Content-Type: application/json" \\\n  -d "{\\"email\\":\\"ci@example.com\\",\\"password\\":\\"$API_PASSWORD\\"}"',
      },
    },
    importSection: {
      heading: 'Convert what you already have',
      intro:
        'Turn a curl command, or a whole shell script, into YAML. Convert it back with `convert yaml` when you need the command again.',
      sample: {
        filename: 'Terminal',
        lang: 'text',
        code: 'curl-runner convert curl "curl -X POST https://api.example.com/orders -H \'Content-Type: application/json\' -d \'{\\"sku\\":\\"A1\\"}\'"\ncurl-runner convert file scripts/api-tests.sh\ncurl-runner convert yaml tests/orders.yaml',
      },
      points: [
        'The conversion reports flags that curl-runner does not support, so you can see what changed.',
      ],
    },
    betterThere: [
      'One-off requests, and scripts that only need the bytes.',
      'Places where you cannot install anything. curl is already on most systems.',
      'Every protocol and flag curl supports, not only HTTP request suites.',
    ],
    betterHere: [
      'Many requests with assertions on status, headers, body and timing.',
      'Variables, values stored from one response and used in the next.',
      'Retries, parallel runs and a summary at the end, with no shell glue.',
      'A report and an exit code for CI that you do not write yourself.',
    ],
    sources: [
      { label: 'curl man page', url: 'https://curl.se/docs/manpage.html' },
      {
        label: 'curl-runner convert docs',
        url: 'https://www.curl-runner.com/docs/features/convert',
      },
    ],
  },
];

export function getAlternativePage(slug: string): AlternativePage | undefined {
  return ALTERNATIVE_PAGES.find((p) => p.slug === slug);
}
