// Reads the records of the page, and shows them as the 3D view and as a table.

const data = JSON.parse(document.querySelector("#data").textContent);
const numbers = document.querySelector("#numbers");

/** Makes the table when a reader opens it, because it can be long. */
function showNumbers() {
  if (numbers.open && !numbers.querySelector("table")) numbers.append(...tableOfRecords(data));
}

document.body.append(tip);
const cloud = new Cloud(data, (i) => linesOf(data, i));
const view = document.querySelector("#view");
if (cloud.works) {
  numbers.open = false;
  view.append(cloud.element, ...legendOf(data, cloud));
} else {
  view.append(make("p", { textContent: "This browser cannot draw in 3D. The table has the same values." }));
}
view.append(make("p", { textContent: `${data.note}.` }));
numbers.addEventListener("toggle", showNumbers);
showNumbers();
