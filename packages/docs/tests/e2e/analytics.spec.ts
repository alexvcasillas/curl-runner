import { expect, type Page, test } from '@playwright/test';

/** Matches both the legacy and the dedicated ingest host. */
const INGEST = /^https:\/\/(in\.)?supapulse\.app\/api\/ingest$/;

type Pageview = { path: string; session_id: string };

/** Fulfils every ingest call locally and records the pageviews it carried. */
async function captureIngest(page: Page): Promise<Pageview[]> {
  const views: Pageview[] = [];
  await page.route(INGEST, async (route) => {
    const body = JSON.parse(route.request().postData() ?? '{}');
    if (body.type === 'pageview') {
      views.push(body.data);
    }
    await route.fulfill({ status: 200, body: '{}' });
  });
  return views;
}

/** Waits for `n` pageviews, then holds long enough for a duplicate to show up. */
async function expectViews(page: Page, views: Pageview[], paths: string[]) {
  await expect.poll(() => views.length).toBeGreaterThanOrEqual(paths.length);
  await page.waitForTimeout(750);
  expect(views.map((v) => v.path)).toEqual(paths);
}

test('initial load sends exactly one pageview', async ({ page }) => {
  const views = await captureIngest(page);
  await page.goto('/');
  await expectViews(page, views, ['/']);
});

test('same-URL replaceState sends no pageview', async ({ page }) => {
  const views = await captureIngest(page);
  await page.goto('/');
  await expectViews(page, views, ['/']);
  await page.evaluate(() => {
    history.replaceState({ ...history.state, probe: 1 }, '', location.href);
    history.replaceState(history.state, '', location.href);
  });
  await expectViews(page, views, ['/']);
});

test('navigation, back and forward each send one pageview in one session', async ({ page }) => {
  const views = await captureIngest(page);
  await page.goto('/');
  await expectViews(page, views, ['/']);

  await page.locator('a[href="/downloads"]').first().click();
  await page.waitForURL('**/downloads');
  await expectViews(page, views, ['/', '/downloads']);

  await page.goBack();
  await page.waitForURL((url) => url.pathname === '/');
  await expectViews(page, views, ['/', '/downloads', '/']);

  await page.goForward();
  await page.waitForURL('**/downloads');
  await expectViews(page, views, ['/', '/downloads', '/', '/downloads']);

  expect(new Set(views.map((v) => v.session_id)).size).toBe(1);
});

test('reload sends one pageview', async ({ page }) => {
  const views = await captureIngest(page);
  await page.goto('/downloads');
  await expectViews(page, views, ['/downloads']);
  await page.reload();
  await expectViews(page, views, ['/downloads', '/downloads']);
});
