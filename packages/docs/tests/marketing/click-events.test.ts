import { describe, expect, it } from 'vitest';
import { clickEvent } from '@/components/pulsora-analytics';

function el(html: string): HTMLElement {
  const root = document.createElement('div');
  root.innerHTML = html;
  return root;
}

describe('clickEvent', () => {
  it('reads the name and data-event-* properties from the clicked element', () => {
    const root = el(
      '<a data-event="download" data-event-product="cli" data-event-platform="linux" data-event-arch="arm64">x</a>',
    );
    expect(clickEvent(root.querySelector('a'))).toEqual({
      name: 'download',
      data: { product: 'cli', platform: 'linux', arch: 'arm64' },
    });
  });

  it('finds the marked ancestor of a nested click target', () => {
    const root = el(
      '<button data-event="install_copy" data-event-method="npm"><svg></svg></button>',
    );
    expect(clickEvent(root.querySelector('svg'))).toEqual({
      name: 'install_copy',
      data: { method: 'npm' },
    });
  });

  it('ignores clicks outside marked elements and empty names', () => {
    const root = el('<a href="/x">plain</a><a data-event="">empty</a>');
    const [plain, empty] = root.querySelectorAll('a');
    expect(clickEvent(plain)).toBeNull();
    expect(clickEvent(empty)).toBeNull();
    expect(clickEvent(null)).toBeNull();
  });

  it('turns multi-word attributes into camelCase properties', () => {
    const root = el('<a data-event="x" data-event-file-name="a.tar.gz">x</a>');
    expect(clickEvent(root.querySelector('a'))?.data).toEqual({ fileName: 'a.tar.gz' });
  });
});
