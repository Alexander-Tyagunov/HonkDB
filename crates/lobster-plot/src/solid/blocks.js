// The blocks of a page: what the 3D view needs, and the same numbers as a table. A place without a
// number is `null`, and it has no block.

function blocksOf({ title, columns, names, values }) {
  const max = Math.max(...values.flat());
  const row = values.findIndex((list) => list.includes(max));
  return {
    title, names, values, max, highest: [row, values[row].indexOf(max)], columnName: (column) => columns[column],
    marks(most) {
      const every = Math.ceil(columns.length / Math.max(most, 1));
      return columns.map((name, column) => [column + 0.5, name]).filter((_, column) => column % every === 0);
    },
  };
}

function tableOfBlocks({ split, value, columns, names, values }) {
  const cells = (kind, scope, texts) => texts.map((textContent) => make(kind, { textContent, ...(scope && { scope }) }));
  const text = (number) => (number === null ? "–" : exact(number));
  return make("table", {}, make("caption", { textContent: value }),
    make("thead", {}, make("tr", {}, ...cells("th", "col", [split, ...columns]))),
    make("tbody", {}, ...values.map((list, i) => (
      make("tr", {}, ...cells("th", "row", [orEmpty(names[i])]), ...cells("td", "", list.map(text)))))));
}
