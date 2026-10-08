import { describe, expect, it } from 'vitest';
import { snippetParts } from './snippet';

describe('snippetParts', () => {
  it('marks the runs between the markers', () => {
    expect(snippetParts('Sound the \u0002horn\u0003 every [30] \u0002seconds\u0003 in fog')).toEqual([
      { text: 'Sound the ', mark: false },
      { text: 'horn', mark: true },
      { text: ' every [30] ', mark: false },
      { text: 'seconds', mark: true },
      { text: ' in fog', mark: false },
    ]);
  });

  it('keeps plain text and drops stray markers', () => {
    expect(snippetParts('')).toEqual([]);
    expect(snippetParts('no [match] here')).toEqual([{ text: 'no [match] here', mark: false }]);
    expect(snippetParts('\u0003a\u0002b')).toEqual([{ text: 'a', mark: false }, { text: 'b', mark: true }]);
  });
});
