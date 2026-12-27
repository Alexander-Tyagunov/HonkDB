// The single records of a page: the texts of a point, the table and the names of the colours.

/** More rows than this make a page slow. */
const MOST_ROWS = 1000;

const day = (days) => new Date(days * 864e5).toISOString().slice(0, 10);
const textOf = ({ isDate, values }, i) => (isDate ? day(values[i]) : exact(values[i]));

function linesOf({ axes, color, names, groups }, i) {
  const lines = axes.map((axis) => `${axis.name}: ${textOf(axis, i)}`);
  return color === null ? lines : [...lines, `${color}: ${orEmpty(names[groups[i]])}`];
}

function tableOfRecords({ axes, color, names, groups }) {
  const cells = (kind, texts) => texts.map((textContent) => make(kind, { textContent }));
  const count = Math.min(groups.length, MOST_ROWS);
  const row = (_, i) => make("tr", {}, ...cells("td", [...axes.map((axis) => textOf(axis, i)),
    ...(color === null ? [] : [orEmpty(names[groups[i]])])]));
  const table = make("table", {},
    make("thead", {}, make("tr", {}, ...cells("th", [...axes.map(({ name }) => name), ...(color === null ? [] : [color])]))),
    make("tbody", {}, ...Array.from({ length: count }, row)));
  if (count === groups.length) return [table];
  const text = `The first ${separated(String(count))} of ${separated(String(groups.length))} points.`;
  return [make("p", { textContent: text }), table];
}

/** The names of the colours. A click on one shows only its records. */
function legendOf({ color, names, first }, cloud) {
  if (color === null) return [];
  const buttons = names.map((name, i) => {
    const button = make("button", { type: "button", className: `k${i + first}`, textContent: orEmpty(name) });
    button.addEventListener("click", () => {
      cloud.select(cloud.group === i ? -1 : i);
      buttons.forEach((other, at) => other.setAttribute("aria-pressed", String(cloud.group === at)));
    });
    button.setAttribute("aria-pressed", "false");
    return button;
  });
  return [make("div", { className: "legend" }, ...buttons)];
}
