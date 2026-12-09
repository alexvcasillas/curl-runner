import { expect, test } from '@playwright/test';

test('/features lists every feature and links to each page', async ({ page }) => {
  const res = await page.goto('/features');
  expect(res?.status()).toBe(200);
  await expect(page.getByRole('heading', { level: 1 })).toBeVisible();
  const cards = page.getByRole('region', { name: 'All features' }).getByRole('link');
  expect(await cards.count()).toBeGreaterThan(10);
  await cards.first().click();
  await expect(page).toHaveURL(/\/features\/[a-z-]+$/);
});

test('header Features link opens /features', async ({ page }) => {
  await page.goto('/');
  await page.getByRole('link', { name: 'Features', exact: true }).first().click();
  await expect(page).toHaveURL(/\/features$/);
});

test('/inst redirects to /downloads', async ({ page }) => {
  const res = await page.goto('/inst');
  expect(res?.status()).toBe(200);
  await expect(page).toHaveURL(/\/downloads$/);
});

test('guessed sitemap names redirect to the sitemap', async ({ request }) => {
  for (const path of ['/sitemap_index.xml', '/sitemap.txt', '/news-sitemap.xml']) {
    const res = await request.get(path, { maxRedirects: 0 });
    expect(res.status(), path).toBe(308);
    expect(new URL(res.headers().location ?? '', 'http://x').pathname, path).toBe('/sitemap.xml');
  }
});
