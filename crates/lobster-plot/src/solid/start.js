// Reads the numbers of the page, and shows them as a table and as the 3D view.

const data = JSON.parse(document.querySelector("#data").textContent);
const numbers = document.querySelector("#numbers");
numbers.append(tableOfBlocks(data));

document.body.append(tip);
const stage = new Stage(blocksOf(data), null);
const view = document.querySelector("#view");
if (stage.works) {
  view.replaceChildren(stage.element);
  numbers.open = false;
} else {
  view.append(make("p", { textContent: "This browser cannot draw in 3D. The table has the same numbers." }));
}
