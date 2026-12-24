// Reads the records of the page, and shows them as the 3D view and as a table.

/** More rows than this make a page slow. */
const MOST_ROWS = 1000;

const data = JSON.parse(document.querySelector("#data").textContent);
const { axes, groups, names, color, note } = data;
const day = (days) => new Date(days * 864e5).toISOString().slice(0, 10);
const textOf = ({ isDate, values }, i) => (isDate ? day(values[i]) : exact(values[i]));

const cells = (kind, texts) => texts.map((textContent) => make(kind, { textContent }));
const numbers = document.querySelector("#numbers");

/** Makes the table when a reader opens it, because it can be long. */
function showNumbers() {
  if (!numbers.open || numbers.querySelector("table")) return;
  const count = Math.min(groups.length, MOST_ROWS);
  const row = (_, i) => make("tr", {}, ...cells("td", [...axes.map((axis) => textOf(axis, i)),
    ...(color === null ? [] : [orEmpty(names[groups[i]])])]));
  if (count < groups.length) {
    numbers.append(make("p", { textContent: `The first ${separated(String(count))} of ${separated(String(groups.length))} points.` }));
  }
  numbers.append(make("table", {},
    make("thead", {}, make("tr", {}, ...cells("th", [...axes.map(({ name }) => name), ...(color === null ? [] : [color])]))),
    make("tbody", {}, ...Array.from({ length: count }, row))));
}

document.body.append(tip);
const cloud = new Cloud(data, (i) => {
  const lines = axes.map((axis) => `${axis.name}: ${textOf(axis, i)}`);
  return color === null ? lines : [...lines, `${color}: ${orEmpty(names[groups[i]])}`];
});
const view = document.querySelector("#view");
if (cloud.works) {
  numbers.open = false;
  view.append(cloud.element);
  if (color !== null) {
    const buttons = names.map((name, i) => {
      const button = make("button", { type: "button", className: `k${i + data.first}`, textContent: orEmpty(name) });
      button.addEventListener("click", () => {
        cloud.select(cloud.group === i ? -1 : i);
        buttons.forEach((other, at) => other.setAttribute("aria-pressed", String(cloud.group === at)));
      });
      button.setAttribute("aria-pressed", "false");
      return button;
    });
    view.append(make("div", { className: "legend" }, ...buttons));
  }
} else {
  view.append(make("p", { textContent: "This browser cannot draw in 3D. The table has the same values." }));
}
view.append(make("p", { textContent: `${note}.` }));
numbers.addEventListener("toggle", showNumbers);
showNumbers();
