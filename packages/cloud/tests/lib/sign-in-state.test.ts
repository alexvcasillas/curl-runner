import { describe, expect, it } from 'vitest';
import { destination, studioPath, studioState } from '@/lib/sign-in';

const STATE = '0123456789abcdef0123456789abcdef';

describe('studio sign-in state', () => {
  it('accepts only 32 lowercase hex digits', () => {
    expect(studioState(STATE)).toBe(STATE);
    for (const bad of [
      undefined,
      null,
      '',
      STATE.toUpperCase(),
      `${STATE}0`,
      'x'.repeat(32),
      `${STATE.slice(1)}&`,
    ]) {
      expect(studioState(bad)).toBeNull();
    }
  });

  it('puts the state on the hand-off page, or nothing', () => {
    expect(studioPath(STATE)).toBe(`/sign-in/studio?state=${STATE}`);
    expect(studioPath('nope')).toBe('/sign-in/studio');
  });

  it('keeps the state through destination only for the studio hand-off page', () => {
    expect(destination(`/sign-in/studio?state=${STATE}`, 'studio')).toBe(
      `/sign-in/studio?state=${STATE}`,
    );
    expect(destination(`/sign-in/device?state=${STATE}`, 'studio')).toBe('/sign-in/studio');
    expect(destination(`/sign-in/studio?state=${STATE}`, 'device')).toBe('/sign-in/device');
    // A web sign-in keeps its own return_to, state or not.
    expect(destination(`/sign-in/studio?state=${STATE}`, 'web')).toBe(
      `/sign-in/studio?state=${STATE}`,
    );
  });
});
