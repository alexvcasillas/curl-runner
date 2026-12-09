'use client';

import { useDeferredValue, useId, useMemo, useState } from 'react';
import { CopyButton } from '@/components/site/CopyButton';
import { HighlightedYaml } from '@/components/tools/HighlightedYaml';
import { useConverters } from '@/components/tools/useConverters';

export const CURL_EXAMPLE = `curl -X POST https://api.example.com/users \\
  -H 'Content-Type: application/json' \\
  -H 'Authorization: Bearer \${API_TOKEN}' \\
  -d '{"name": "Ada Lovelace", "role": "admin"}'`;

const PANE = 'min-w-0 overflow-hidden rounded-[14px] border border-line bg-surface';
const BAR =
  'flex h-11 items-center gap-2 border-b border-hairline pr-0 pl-4 font-mono text-[13px] text-fg-secondary';

export function CurlToYamlTool() {
  const state = useConverters();
  const [input, setInput] = useState(CURL_EXAMPLE);
  const deferred = useDeferredValue(input);
  const inputId = useId();
  const result = useMemo(
    () => (state.status === 'ready' ? state.converters.curlToYaml(deferred) : null),
    [state, deferred],
  );

  return (
    <div className="grid gap-4 lg:grid-cols-2">
      <div className={PANE}>
        <div className={BAR}>
          <label htmlFor={inputId} className="grow">
            curl command
          </label>
        </div>
        <textarea
          id={inputId}
          value={input}
          onChange={(e) => setInput(e.target.value)}
          spellCheck={false}
          autoComplete="off"
          autoCapitalize="off"
          rows={12}
          className="block min-h-[320px] w-full resize-y border-0 bg-transparent px-[22px] py-5 font-mono text-[13.5px] leading-[1.75] text-fg outline-none focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-brand"
          placeholder="curl https://api.example.com/health"
        />
      </div>

      <div className={PANE}>
        <div className={BAR}>
          <span className="grow truncate">test.yaml</span>
          {result?.ok ? <CopyButton text={result.yaml} label="Copy YAML" /> : null}
        </div>
        <div aria-live="polite" className="min-w-0">
          {state.status === 'loading' ? (
            <p className="m-0 px-[22px] py-5 text-sm text-fg-tertiary">Loading the converter...</p>
          ) : state.status === 'error' ? (
            <p role="alert" className="m-0 px-[22px] py-5 text-sm text-error">
              The converter couldn't load. Reload the page, or run{' '}
              <code className="font-mono">curl-runner convert curl "..."</code> locally.
            </p>
          ) : result && !result.ok ? (
            <p role="alert" className="m-0 px-[22px] py-5 text-sm text-error">
              {result.error}
            </p>
          ) : result?.ok ? (
            <>
              <HighlightedYaml source={result.yaml} label="Converted YAML" />
              {result.warnings.length > 0 ? (
                <ul className="m-0 list-none border-t border-hairline px-[22px] py-4 text-[13px] text-yaml-string">
                  {result.warnings.map((w) => (
                    <li key={w}>{w}</li>
                  ))}
                </ul>
              ) : null}
            </>
          ) : null}
        </div>
        {state.status === 'ready' ? (
          <p className="m-0 border-t border-hairline px-[22px] py-3 font-mono text-xs text-fg-tertiary">
            Same converter as curl-runner {state.converters.version}
          </p>
        ) : null}
      </div>
    </div>
  );
}
