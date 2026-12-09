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

type Sent = { type: string; data: { event_name?: string; event_data?: Record<string, string> } };

/** Fulfils every ingest call locally and records all of them, not only pageviews. */
async function captureAll(page: Page): Promise<Sent[]> {
  const sent: Sent[] = [];
  await page.route(INGEST, async (route) => {
    sent.push(JSON.parse(route.request().postData() ?? '{}'));
    await route.fulfill({ status: 200, body: '{}' });
  });
  // Downloads and other sites are never fetched.
  await page.route(/^https:\/\/(github\.com|objects\.githubusercontent\.com)\//, (r) => r.abort());
  return sent;
}

const events = (sent: Sent[], name: string) =>
  sent
    .filter((s) => s.type === 'event' && s.data.event_name === name)
    .map((s) => s.data.event_data);

test('a binary download sends one download event with platform and arch', async ({ page }) => {
  const sent = await captureAll(page);
  await page.goto('/downloads');
  const link = page.locator('a[data-event="download"][data-event-product="cli"]').first();
  const platform = await link.getAttribute('data-event-platform');
  const arch = await link.getAttribute('data-event-arch');
  expect(platform).toBeTruthy();
  await link.click({ noWaitAfter: true });
  await expect.poll(() => events(sent, 'download')).toEqual([{ product: 'cli', platform, arch }]);
});

test('copying an install command sends install_copy with the method', async ({ page, context }) => {
  await context.grantPermissions(['clipboard-read', 'clipboard-write']);
  const sent = await captureAll(page);
  await page.goto('/');
  await page.getByRole('button', { name: 'Copy install command' }).first().click();
  await expect.poll(() => events(sent, 'install_copy')).toHaveLength(1);
  expect(events(sent, 'install_copy')[0]?.method).toMatch(/^[a-z-]+$/);
});

test('leaving a page sends its engagement', async ({ page }) => {
  const sent = await captureAll(page);
  await page.goto('/docs');
  await expect.poll(() => sent.filter((s) => s.type === 'pageview')).toHaveLength(1);
  await page.locator('a[href="/downloads"]').first().click();
  await page.waitForURL('**/downloads');
  await expect.poll(() => sent.filter((s) => s.type === 'engagement').length).toBeGreaterThan(0);
});
