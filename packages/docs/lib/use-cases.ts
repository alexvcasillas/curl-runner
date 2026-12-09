// Copy and examples for the two use-case pages. Every YAML string here is checked with
// `curl-runner validate --strict` in tests/marketing/use-cases.test.tsx, and the exit codes in
// CI_EXIT_ROWS were confirmed against curl-runner 2.14.0.

export const LOCAL_PATH = '/use-cases/local-api-testing';
export const CI_PATH = '/use-cases/ci-api-testing';

export const LOCAL_TITLE = 'Local API testing with YAML';
export const LOCAL_DESCRIPTION =
  'Test an API on your machine with a YAML file: write requests and checks, run them against localhost, re-run on every save with watch mode, and read the exit code.';

export const CI_TITLE = 'API testing in CI with GitHub Actions';
export const CI_DESCRIPTION =
  'Run API tests in CI with one binary. A GitHub Actions workflow, the exit codes for --continue-on-error, --strict-exit and --fail-on, and JSON results as a build artifact.';

/** The CLI version the workflow pins. Bump it with a release; the test keeps it semver-shaped. */
export const PINNED_CLI_VERSION = '2.14.0';

export const LOCAL_YAML = `
requests:
  - name: Health check
    url: \${BASE_URL:http://localhost:3000}/health
    expect:
      status: 200
      responseTime: "< 500"
      body:
        status: ok

  - name: Fetch the user
    url: \${BASE_URL:http://localhost:3000}/users/1
    headers:
      Accept: application/json
    expect:
      status: 200
      body:
        id: 1
`;

export const CI_YAML = `
requests:
  - name: Health check
    url: \${BASE_URL}/health
    expect:
      status: 200
      responseTime: "< 1000"

  - name: List users
    url: \${BASE_URL}/users
    headers:
      Authorization: Bearer \${API_TOKEN}
    expect:
      status: 200
`;

export const CI_SETTINGS_YAML = `
global:
  continueOnError: true
  ci:
    strictExit: true

requests:
  - name: Health check
    url: \${BASE_URL}/health
    expect:
      status: 200
`;

export const CI_WORKFLOW = `
name: API tests
on:
  pull_request:
  push:
    branches: [main]

jobs:
  api-tests:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4

      - name: Install curl-runner
        run: npm install -g @curl-runner/cli@${PINNED_CLI_VERSION}

      - name: Validate the YAML
        run: curl-runner validate --strict "tests/**/*.yaml"

      - name: Run API tests
        env:
          BASE_URL: https://staging.example.com
          API_TOKEN: \${{ secrets.API_TOKEN }}
        run: >
          curl-runner tests/
          --continue-on-error
          --strict-exit
          --output-format json
          --output results.json

      - name: Upload results
        if: always()
        uses: actions/upload-artifact@v4
        with:
          name: api-test-results
          path: results.json
`;

/** Every YAML example on both pages, by file name. */
export const USE_CASE_EXAMPLES: Record<string, string> = {
  'local.yaml': LOCAL_YAML,
  'ci.yaml': CI_YAML,
  'ci-settings.yaml': CI_SETTINGS_YAML,
};

/** One failing request in a three-request file. Confirmed by running each command. */
export const CI_EXIT_ROWS: { command: string; exit: string; note: string }[] = [
  {
    command: 'curl-runner tests/',
    exit: '1',
    note: 'Stops at the first failure. The requests after it do not run.',
  },
  {
    command: 'curl-runner tests/ --continue-on-error',
    exit: '0',
    note: 'Runs everything and still exits 0 when requests fail.',
  },
  {
    command: 'curl-runner tests/ --continue-on-error --strict-exit',
    exit: '1',
    note: 'Runs everything, then exits 1. Use this in CI.',
  },
  {
    command: 'curl-runner tests/ --continue-on-error --fail-on-percentage 40',
    exit: '0',
    note: '1 of 3 is 33%, which is not above 40%.',
  },
  {
    command: 'curl-runner tests/ --continue-on-error --fail-on-percentage 20',
    exit: '1',
    note: '33% is above 20%.',
  },
  {
    command: 'curl-runner tests/ --fail-on 0',
    exit: '1',
    note: 'One failure is more than zero.',
  },
];

/** Cases that exit 1 even with --continue-on-error. Also confirmed by running them. */
export const CI_OTHER_EXITS: string[] = [
  'A YAML file that does not parse.',
  'No YAML files found at the path you gave.',
  'A variable that is not set inside a url. The request fails with Invalid URL.',
];
