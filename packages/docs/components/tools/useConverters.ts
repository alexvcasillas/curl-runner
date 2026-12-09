'use client';

import { useEffect, useState } from 'react';
import { type Converters, loadConverters } from '@/lib/converters';

export type ConvertersState =
  | { status: 'loading' }
  | { status: 'ready'; converters: Converters }
  | { status: 'error' };

/** Loads the WebAssembly converters after the page renders. */
export function useConverters(): ConvertersState {
  const [state, setState] = useState<ConvertersState>({ status: 'loading' });
  useEffect(() => {
    let live = true;
    loadConverters().then(
      (converters) => live && setState({ status: 'ready', converters }),
      () => live && setState({ status: 'error' }),
    );
    return () => {
      live = false;
    };
  }, []);
  return state;
}
