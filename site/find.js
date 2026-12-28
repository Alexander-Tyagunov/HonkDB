// Finds the sections of the documents that have all words of a search. It looks at every section, so it misses none.

const LETTER = /[\p{L}\p{N}]/u;

/** If the word is at the start of a word of the text. It compares signs and builds no pattern from what a visitor types. */
function starts(text, word) {
  for (let at = text.indexOf(word); at >= 0; at = text.indexOf(word, at + 1)) {
    if (at === 0 || !LETTER.test(text[at - 1])) return true;
  }
  return false;
}

/** The rows of search.json, ready for `find`. */
export const prepare = (rows) =>
  rows.map(([address, title, text]) => ({
    address, title, text, inTitle: title.toLowerCase(), inText: text.toLowerCase(),
  }));

/** The best section is first. A word in the title counts more, and at the start of a word more than inside. */
export function find(sections, words) {
  const found = [];
  for (const section of sections) {
    let points = 0;
    const fits = words.every((word) => {
      const inTitle = section.inTitle.includes(word), inText = section.inText.includes(word);
      if (inTitle) points += starts(section.inTitle, word) ? 12 : 5;
      if (inText) points += (starts(section.inText, word) ? 3 : 1) + Math.min(section.inText.split(word).length - 1, 5) * 0.4;
      return inTitle || inText;
    });
    if (fits) found.push({ section, points: points - section.title.split(" > ").length * 0.6 });
  }
  return found.sort((a, b) => b.points - a.points);
}
