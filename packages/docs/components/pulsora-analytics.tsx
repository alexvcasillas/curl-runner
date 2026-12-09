'use client';

import { SupapulseProvider, useSupapulse } from '@supapulse/react';
import { useEffect } from 'react';

const config = {
  apiToken: 'pub_X62LKER4NpQqrkZ8A7oIbJMFR1k6an0u',
  // Clicks on links to other hosts (GitHub, releases) and to files.
  autoOutbound: true,
  autoDownloads: true,
  // Scroll depth and time on page, sent when the page is left.
  engagement: true,
};

/**
 * The event a click sends: `data-event` on the clicked element or an ancestor names it,
 * and its `data-event-*` attributes are the properties (`data-event-platform` → `platform`).
 * Server components can mark links this way without a client wrapper.
 */
export function clickEvent(
  target: EventTarget | null,
): { name: string; data: Record<string, string> } | null {
  if (!(target instanceof Element)) {
    return null;
  }
  const el = target.closest<HTMLElement>('[data-event]');
  const name = el?.dataset.event;
  if (!el || !name) {
    return null;
  }
  const data: Record<string, string> = {};
  for (const [key, value] of Object.entries(el.dataset)) {
    if (key.startsWith('event') && key !== 'event' && value !== undefined) {
      data[key[5].toLowerCase() + key.slice(6)] = value;
    }
  }
  return { name, data };
}

function ClickEvents() {
  const supapulse = useSupapulse();
  useEffect(() => {
    function onClick(e: MouseEvent) {
      const event = clickEvent(e.target);
      if (event) {
        void supapulse.event(event.name, event.data);
      }
    }
    // Capture, so a handler that stops propagation can't hide the click.
    document.addEventListener('click', onClick, true);
    return () => document.removeEventListener('click', onClick, true);
  }, [supapulse]);
  return null;
}

export function PulsoraAnalytics({ children }: { children: React.ReactNode }) {
  return (
    <SupapulseProvider config={config}>
      <ClickEvents />
      {children}
    </SupapulseProvider>
  );
}
