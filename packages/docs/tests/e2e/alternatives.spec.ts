import { expect, test } from '@playwright/test';

const PAGES = [
  { slug: 'postman', h1: 'curl-runner vs Postman' },
  { slug: 'insomnia', h1: 'curl-runner vs Insomnia' },
  { slug: 'bruno', h1: 'curl-runner vs Bruno' },
  { slug: 'curl', h1: 'curl-runner vs curl' },
];

for (const { slug, h1 } of PAGES) {
  test(`/alternatives/${slug} responds 200 with its h1`, async ({ page }) => {
    const response = await page.goto(`/alternatives/${slug}`);
    expect(response?.status()).toBe(200);
    await expect(page.getByRole('heading', { level: 1 })).toHaveText(h1);
    await expect(page.getByRole('table')).toBeVisible();
    await expect(page.getByRole('link', { name: 'Install curl-runner' }).first()).toBeVisible();
  });

  test(`index links to /alternatives/${slug}`, async ({ page }) => {
    await page.goto('/alternatives');
    await page.locator(`a[href="/alternatives/${slug}"]`).first().click();
    await expect(page).toHaveURL(new RegExp(`/alternatives/${slug}$`));
    await expect(page.getByRole('heading', { level: 1 })).toHaveText(h1);
  });
}

test('an unknown tool is a 404', async ({ page }) => {
  const response = await page.goto('/alternatives/not-a-tool');
  expect(response?.status()).toBe(404);
});
