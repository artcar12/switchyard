// Search snippets (GET /api/search `snippet`): the core marks each matched token with U+0002
// before and U+0003 after. Control characters, so brackets and the like in session text stay text.

const OPEN = '\u0002';
const CLOSE = '\u0003';

/** A snippet as runs of text, `mark` for the matched ones. Stray markers are dropped. */
export function snippetParts(text: string): { text: string; mark: boolean }[] {
  const out: { text: string; mark: boolean }[] = [];
  let mark = false;
  let run = '';
  const flush = () => {
    if (run) out.push({ text: run, mark });
    run = '';
  };
  for (const ch of text) {
    if (ch === OPEN || ch === CLOSE) {
      flush();
      mark = ch === OPEN;
    } else {
      run += ch;
    }
  }
  flush();
  return out;
}
