// What the drawing of the web app takes from other files there. A page has only these small parts,
// and it puts each text on the page as text.

const orEmpty = (name) => name || "Empty";
const separated = (text) => {
  const [whole, ...rest] = text.split(".");
  return [whole.replace(/\B(?=(\d{3})+$)/g, ","), ...rest].join(".");
};

function make(name, values = {}, ...children) {
  const element = Object.assign(document.createElement(name), values);
  element.append(...children);
  return element;
}

const tip = make("div", { className: "tip", hidden: true });

function hideTip() {
  tip.hidden = true;
  tip.replaceChildren();
}

function showTip(x, y, value, ...lines) {
  putTip(x, y, make("strong", { textContent: value }), ...lines.map((textContent) => make("span", { textContent })));
}

function putTip(x, y, ...content) {
  tip.replaceChildren(...content);
  tip.hidden = false;
  const left = x + 16 + tip.offsetWidth > innerWidth ? x - tip.offsetWidth - 12 : x + 16;
  const top = y + 16 + tip.offsetHeight > innerHeight ? y - tip.offsetHeight - 12 : y + 16;
  tip.style.transform = `translate(${Math.max(left, 4)}px, ${Math.max(top, 4)}px)`;
}
