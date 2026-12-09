import { safeReturnTo } from './return-to';

/** Who is signing in. `device` is the CLI, `studio` is the desktop app. The API call is always `web`. */
export type SignInClient = 'web' | 'device' | 'studio';
export type Provider = 'github' | 'google';

export const DEVICE_PATH = '/sign-in/device';
export const STUDIO_PATH = '/sign-in/studio';

/** The short-lived OAuth binding, readable only on the sign-in pages. */
export const OAUTH_COOKIE = 'cr_oauth';
/** Where an emailed link should land: the link itself carries no destination. */
export const RETURN_COOKIE = 'cr_return_to';
/** Ten minutes, as long as the code and the OAuth state live. */
export const FLOW_MAX_AGE = 600;
export const FLOW_PATH = '/sign-in';

export const PROVIDER_NAMES: Record<Provider, string> = { github: 'GitHub', google: 'Google' };

export function isProvider(value: string): value is Provider {
  return value === 'github' || value === 'google';
}

export function parseClient(value: unknown): SignInClient {
  return value === 'device' || value === 'studio' ? value : 'web';
}

/** First value of a query parameter. */
export function first(value: string | string[] | undefined): string | undefined {
  return Array.isArray(value) ? value[0] : value;
}

/**
 * The studio's sign-in `state`: 32 lowercase hex digits. The studio sends it with
 * `/sign-in?client=studio&state=…` and only accepts a callback that echoes it back,
 * so a link on another site can't sign the studio in to someone else's account.
 */
export function studioState(value: unknown): string | null {
  return typeof value === 'string' && /^[0-9a-f]{32}$/.test(value) ? value : null;
}

/** The studio hand-off page, carrying the sign-in's `state` when it has one. */
export function studioPath(state: unknown): string {
  const s = studioState(state);
  return s ? `${STUDIO_PATH}?state=${s}` : STUDIO_PATH;
}

/** The `state` in a `return_to` that points at the studio hand-off page. */
function stateIn(returnTo: unknown): string | null {
  if (typeof returnTo !== 'string' || !returnTo.startsWith(`${STUDIO_PATH}?`)) {
    return null;
  }
  return studioState(new URLSearchParams(returnTo.slice(STUDIO_PATH.length + 1)).get('state'));
}

/**
 * Where to go once signed in: the hand-off page for the CLI and the studio (keeping
 * the studio's `state`), else a safe `return_to`.
 */
export function destination(returnTo: unknown, client: SignInClient): string {
  if (client === 'device') {
    return DEVICE_PATH;
  }
  if (client === 'studio') {
    return studioPath(stateIn(returnTo));
  }
  return safeReturnTo(typeof returnTo === 'string' ? returnTo : null);
}

/** A sign-in step that went wrong, as the page that shows it needs it. */
export type AuthProblem = {
  title: string;
  body: string;
  actionLabel: string;
  actionHref: string;
  /** An extra info notice under the action. */
  hint?: string;
};
