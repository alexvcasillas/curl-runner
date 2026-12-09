import { readFileSync } from 'node:fs';
import { expect, test } from '@playwright/test';

const COLLECTION = JSON.stringify({
  info: {
    name: 'Pet Store',
    schema: 'https://schema.getpostman.com/json/collection/v2.1.0/collection.json',
  },
  variable: [
    { key: 'baseUrl', value: 'https://api.example.com' },
    { key: 'apiKey', value: 'sk_live_do_not_leak' },
  ],
  auth: { type: 'bearer', bearer: [{ key: 'token', value: '{{apiKey}}' }] },
  item: [
    {
      name: 'Pets',
      item: [
        { name: 'List pets', request: { method: 'GET', url: '{{baseUrl}}/pets' } },
        {
          name: 'Create pet',
          request: {
            method: 'POST',
            url: '{{baseUrl}}/pets',
            body: { mode: 'raw', raw: '{"name":"Rex"}', options: { raw: { language: 'json' } } },
          },
          event: [{ listen: 'test', script: { exec: ["pm.test('created')"] } }],
        },
      ],
    },
  ],
});

/** Fails the test if the page sends anything but its own static assets. */
function watchRequests(page: import('@playwright/test').Page, origin: string) {
  const offsite: string[] = [];
  page.on('request', (r) => {
    const url = new URL(r.url());
    if (url.origin !== origin && !url.hostname.endsWith('supapulse.app')) {
      offsite.push(r.url());
    }
    if (url.origin === origin && r.method() !== 'GET') {
      offsite.push(`${r.method()} ${r.url()}`);
    }
  });
  return offsite;
}

test('curl to YAML converts as you type', async ({ page, baseURL }) => {
  const offsite = watchRequests(page, new URL(baseURL ?? '').origin);
  await page.goto('/tools/curl-to-yaml');
  const output = page.getByRole('region', { name: 'Converted YAML' });
  await expect(output).toContainText('method: POST');
  await expect(output).toContainText('name: Ada Lovelace');

  const input = page.getByLabel('curl command');
  await input.fill(
    `curl -X PUT 'https://api.example.com/items/1' -H "X-Team: a b" -d '{"done":true}'`,
  );
  await expect(output).toContainText('method: PUT');
  await expect(output).toContainText('X-Team: a b');
  await expect(output).toContainText('done: true');
  await expect(page.getByText(/Same converter as curl-runner \d+\.\d+\.\d+/)).toBeVisible();

  await input.fill('wget https://example.com');
  await expect(page.getByRole('alert').filter({ hasText: 'start with `curl`' })).toBeVisible();
  expect(offsite).toEqual([]);
});

test('Postman to YAML converts a file and downloads a zip without leaking secrets', async ({
  page,
  baseURL,
}) => {
  const offsite = watchRequests(page, new URL(baseURL ?? '').origin);
  await page.goto('/tools/postman-to-yaml');
  await page.getByLabel('Open collection file').setInputFiles({
    name: 'pet-store.json',
    mimeType: 'application/json',
    buffer: Buffer.from(COLLECTION),
  });

  await expect(page.getByText('Pet Store', { exact: true })).toBeVisible();
  await expect(page.getByText(/2 requests in 2 files, 1 folder/)).toBeVisible();
  await expect(page.getByText('Needs your attention', { exact: true })).toBeVisible();
  const files = page.getByRole('navigation', { name: 'Converted files' }).getByRole('button');
  await expect(files).toHaveCount(2);
  await files.nth(1).click();
  await expect(page.locator('pre[role="region"]').first()).toContainText('POST');
  await expect(page.getByRole('region', { name: '.env' })).toContainText('# Imported from Postman');
  // The input box shows the file as loaded; the converted output must not carry the secret.
  await expect(page.getByRole('region', { name: 'Conversion result' })).not.toContainText(
    'sk_live_do_not_leak',
  );

  const [download] = await Promise.all([
    page.waitForEvent('download'),
    page.getByRole('button', { name: 'Download .zip' }).click(),
  ]);
  expect(download.suggestedFilename()).toBe('pet-store.zip');
  const zip = readFileSync(await download.path());
  expect(zip.subarray(0, 4).toString('hex')).toBe('504b0304');
  expect(zip.toString('latin1')).toContain('pet-store/.env');
  expect(zip.toString('latin1')).not.toContain('sk_live_do_not_leak');
  expect(offsite).toEqual([]);
});

test('Postman to YAML explains a document that is not a collection', async ({ page }) => {
  await page.goto('/tools/postman-to-yaml');
  await page.getByLabel(/Postman collection/).fill('{"openapi": "3.1.0"}');
  await expect(
    page.getByRole('alert').filter({ hasText: 'Not a Postman collection' }),
  ).toBeVisible();
});

test('/tools links both converters', async ({ page }) => {
  await page.goto('/tools');
  await page.getByRole('link', { name: /Postman to YAML/ }).click();
  await expect(page).toHaveURL(/\/tools\/postman-to-yaml$/);
});
