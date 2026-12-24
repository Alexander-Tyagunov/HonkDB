// Reads the numbers of the page, and shows them as a table and as the 3D view.

const { title, split, value, columns, names, values } = JSON.parse(document.querySelector("#data").textContent);

const max = Math.max(...values.flat());
const row = values.findIndex((list) => list.includes(max));
const table = {
  title, names, values, max, highest: [row, values[row].indexOf(max)], columnName: (column) => columns[column],
  marks(most) {
    const every = Math.ceil(columns.length / Math.max(most, 1));
    return columns.map((name, column) => [column + 0.5, name]).filter((_, column) => column % every === 0);
  },
};

const cells = (kind, scope, texts) => texts.map((textContent) => make(kind, { textContent, ...(scope && { scope }) }));
const numbers = document.querySelector("#numbers");
numbers.append(make("table", {}, make("caption", { textContent: value }),
  make("thead", {}, make("tr", {}, ...cells("th", "col", [split, ...columns]))),
  make("tbody", {}, ...values.map((list, i) => (
    make("tr", {}, ...cells("th", "row", [orEmpty(names[i])]), ...cells("td", "", list.map(exact))))))));

document.body.append(tip);
const stage = new Stage(table, null);
const view = document.querySelector("#view");
if (stage.works) {
  view.replaceChildren(stage.element);
  numbers.open = false;
} else {
  view.append(make("p", { textContent: "This browser cannot draw in 3D. The table has the same numbers." }));
}
