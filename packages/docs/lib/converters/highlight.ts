// A small YAML highlighter for the browser tools, in the site's code theme
// (lib/shiki-theme.ts): keys, quoted strings and comments. Shiki is too heavy to
// ship to the client for this.

export type TokenKind = 'key' | 'string' | 'comment' | 'plain';

export interface Token {
  kind: TokenKind;
  text: string;
}

export const TOKEN_COLORS: Record<TokenKind, string | undefined> = {
  key: '#22D3EE',
  string: '#F5A97F',
  comment: '#8A8A8A',
  plain: undefined,
};

const KEY = /^(\s*(?:-\s+)?)([^\s#'"][^:#]*?|"[^"]*"|'[^']*')(:)(?=\s|$)/;

/** Splits one line of YAML into tokens; joining their text gives the line back. */
export function tokenizeLine(line: string): Token[] {
  const tokens: Token[] = [];
  let rest = line;
  const key = KEY.exec(rest);
  if (key) {
    if (key[1]) {
      tokens.push({ kind: 'plain', text: key[1] });
    }
    tokens.push({ kind: 'key', text: key[2] });
    tokens.push({ kind: 'plain', text: key[3] });
    rest = rest.slice(key[0].length);
  }
  let plain = '';
  let i = 0;
  const flush = () => {
    if (plain) {
      tokens.push({ kind: 'plain', text: plain });
    }
    plain = '';
  };
  while (i < rest.length) {
    const ch = rest[i];
    // `#` starts a comment at the start of what's left or after whitespace (`a#b` is text).
    if (ch === '#' && (i === 0 || /\s/.test(rest[i - 1]))) {
      flush();
      tokens.push({ kind: 'comment', text: rest.slice(i) });
      return tokens;
    }
    if (ch === '"' || ch === "'") {
      let j = i + 1;
      while (j < rest.length) {
        if (ch === '"' && rest[j] === '\\') {
          j += 2;
          continue;
        }
        if (rest[j] === ch) {
          if (ch === "'" && rest[j + 1] === "'") {
            j += 2;
            continue;
          }
          break;
        }
        j++;
      }
      flush();
      tokens.push({ kind: 'string', text: rest.slice(i, j + 1) });
      i = j + 1;
      continue;
    }
    plain += ch;
    i++;
  }
  flush();
  return tokens;
}
