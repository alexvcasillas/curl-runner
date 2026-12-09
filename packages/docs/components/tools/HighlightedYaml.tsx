import { TOKEN_COLORS, tokenizeLine } from '@/lib/converters/highlight';

/** YAML in the site's code theme, highlighted in the browser. */
export function HighlightedYaml({ source, label }: { source: string; label: string }) {
  const lines = source.replace(/\n$/, '').split('\n');
  return (
    <pre
      // biome-ignore lint/a11y/noNoninteractiveTabindex: keyboard-scrollable code
      tabIndex={0}
      role="region"
      aria-label={label}
      className="m-0 max-h-[560px] overflow-auto px-[22px] py-5 font-mono text-[13.5px] leading-[1.75] text-fg focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-brand"
    >
      <code>
        {lines.map((line, i) => (
          <span key={i} className="block min-h-[1lh]">
            {tokenizeLine(line).map((t, j) => (
              <span
                key={j}
                style={TOKEN_COLORS[t.kind] ? { color: TOKEN_COLORS[t.kind] } : undefined}
              >
                {t.text}
              </span>
            ))}
          </span>
        ))}
      </code>
    </pre>
  );
}
