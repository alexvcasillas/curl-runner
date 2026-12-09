'use client';

import { Download, FileText, Upload } from 'lucide-react';
import { type DragEvent, useId, useMemo, useState } from 'react';
import { CopyButton } from '@/components/site/CopyButton';
import { HighlightedYaml } from '@/components/tools/HighlightedYaml';
import { useConverters } from '@/components/tools/useConverters';
import type { PostmanResult } from '@/lib/converters';
import { zip } from '@/lib/converters/zip';

const PANE = 'min-w-0 overflow-hidden rounded-[14px] border border-line bg-surface';
const BAR =
  'flex h-11 items-center gap-2 border-b border-hairline pr-0 pl-4 font-mono text-[13px] text-fg-secondary';
const BUTTON =
  'inline-flex h-11 cursor-pointer items-center gap-2 rounded-lg border border-line px-4 text-sm text-fg transition-colors hover:bg-hover focus-visible:outline-2 focus-visible:outline-brand';

export function archiveEntries(result: Extract<PostmanResult, { ok: true }>) {
  const root = result.folder;
  return [
    ...result.files.map((f) => ({ path: `${root}/${f.path}`, content: f.yaml })),
    ...(result.env ? [{ path: `${root}/.env`, content: result.env }] : []),
    ...(result.readme ? [{ path: `${root}/README.md`, content: result.readme }] : []),
  ];
}

function download(name: string, bytes: Uint8Array<ArrayBuffer>) {
  const url = URL.createObjectURL(new Blob([bytes], { type: 'application/zip' }));
  const a = document.createElement('a');
  a.href = url;
  a.download = name;
  a.click();
  URL.revokeObjectURL(url);
}

export function PostmanToYamlTool() {
  const state = useConverters();
  const [text, setText] = useState('');
  const [fileName, setFileName] = useState<string | null>(null);
  const [selected, setSelected] = useState(0);
  const [dragging, setDragging] = useState(false);
  const pasteId = useId();
  const fileId = useId();

  const result = useMemo(() => {
    if (state.status !== 'ready' || !text.trim()) {
      return null;
    }
    return state.converters.postmanToYaml(text);
  }, [state, text]);

  async function open(file: File | undefined) {
    if (!file) {
      return;
    }
    setFileName(file.name);
    setSelected(0);
    setText(await file.text());
  }

  function onDrop(e: DragEvent) {
    e.preventDefault();
    setDragging(false);
    void open(e.dataTransfer.files[0]);
  }

  const current = result?.ok
    ? result.files[Math.min(selected, result.files.length - 1)]
    : undefined;

  return (
    <div className="flex flex-col gap-4">
      <section
        aria-label="Collection"
        className={`${PANE} ${dragging ? 'border-brand' : ''}`}
        onDragOver={(e) => {
          e.preventDefault();
          setDragging(true);
        }}
        onDragLeave={() => setDragging(false)}
        onDrop={onDrop}
      >
        <div className={BAR}>
          <label htmlFor={pasteId} className="grow">
            {fileName ?? 'Postman collection (v2.0 or v2.1 JSON)'}
          </label>
        </div>
        <div className="flex flex-wrap items-center gap-3 border-b border-hairline px-[22px] py-4">
          <label htmlFor={fileId} className={BUTTON}>
            <Upload aria-hidden="true" className="size-4" />
            Open collection file
          </label>
          <input
            id={fileId}
            type="file"
            accept=".json,application/json"
            className="sr-only"
            onChange={(e) => void open(e.target.files?.[0])}
          />
          <span className="text-sm text-fg-tertiary">
            or drop it here, or paste the JSON below.
          </span>
        </div>
        <textarea
          id={pasteId}
          value={text}
          onChange={(e) => {
            setFileName(null);
            setSelected(0);
            setText(e.target.value);
          }}
          spellCheck={false}
          autoComplete="off"
          rows={8}
          placeholder='{"info": {"name": "My API", "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json"}, "item": []}'
          className="block min-h-[180px] w-full resize-y border-0 bg-transparent px-[22px] py-5 font-mono text-[13px] leading-[1.7] text-fg outline-none focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-brand"
        />
      </section>

      <section aria-live="polite" aria-label="Conversion result">
        {state.status === 'loading' ? (
          <p className="m-0 text-sm text-fg-tertiary">Loading the converter...</p>
        ) : state.status === 'error' ? (
          <p role="alert" className="m-0 text-sm text-error">
            The converter couldn't load. Reload the page, or run{' '}
            <code className="font-mono">curl-runner convert postman collection.json</code> locally.
          </p>
        ) : result && !result.ok ? (
          <p role="alert" className="m-0 text-sm text-error">
            {result.error}
          </p>
        ) : result?.ok ? (
          <div className="flex flex-col gap-4">
            <div className="flex flex-wrap items-center gap-4">
              <p className="m-0 grow text-[15px] text-fg">
                <strong>{result.name}</strong>: {result.requests}{' '}
                {result.requests === 1 ? 'request' : 'requests'} in {result.files.length}{' '}
                {result.files.length === 1 ? 'file' : 'files'}
                {result.folders > 0
                  ? `, ${result.folders} ${result.folders === 1 ? 'folder' : 'folders'}`
                  : ''}
                .
              </p>
              <button
                type="button"
                className={BUTTON}
                onClick={() => download(`${result.folder}.zip`, zip(archiveEntries(result)))}
              >
                <Download aria-hidden="true" className="size-4" />
                Download .zip
              </button>
            </div>

            {result.attention.length > 0 ? (
              <div className="rounded-[14px] border border-line px-[22px] py-4">
                <p className="m-0 mb-2 text-sm font-semibold text-fg">Needs your attention</p>
                <ul className="m-0 flex list-disc flex-col gap-1 pl-5 text-[14px] text-fg-secondary">
                  {result.attention.map((a) => (
                    <li key={a}>{a}</li>
                  ))}
                </ul>
              </div>
            ) : null}

            <div className="grid gap-4 lg:grid-cols-[280px_1fr]">
              <nav aria-label="Converted files" className={PANE}>
                <ul className="m-0 max-h-[560px] list-none overflow-auto p-2">
                  {result.files.map((f, i) => (
                    <li key={f.path}>
                      <button
                        type="button"
                        aria-current={f === current ? 'true' : undefined}
                        onClick={() => setSelected(i)}
                        className={`flex min-h-11 w-full cursor-pointer items-center gap-2 rounded-lg px-3 text-left font-mono text-[12.5px] break-all focus-visible:outline-2 focus-visible:outline-brand ${f === current ? 'bg-selected text-fg' : 'text-fg-secondary hover:bg-hover'}`}
                      >
                        <FileText aria-hidden="true" className="size-3.5 shrink-0" />
                        {f.path}
                      </button>
                    </li>
                  ))}
                </ul>
              </nav>
              {current ? (
                <div className={PANE}>
                  <div className={BAR}>
                    <span className="grow truncate">{current.path}</span>
                    <CopyButton text={current.yaml} label={`Copy ${current.path}`} />
                  </div>
                  <HighlightedYaml source={current.yaml} label={current.path} />
                </div>
              ) : null}
            </div>

            {result.env ? (
              <div className={PANE}>
                <div className={BAR}>
                  <span className="grow truncate">.env</span>
                  <CopyButton text={result.env} label="Copy .env" />
                </div>
                <HighlightedYaml source={result.env} label=".env" />
              </div>
            ) : null}
          </div>
        ) : null}
      </section>

      {state.status === 'ready' ? (
        <p className="m-0 font-mono text-xs text-fg-tertiary">
          Same importer as curl-runner {state.converters.version}
        </p>
      ) : null}
    </div>
  );
}
