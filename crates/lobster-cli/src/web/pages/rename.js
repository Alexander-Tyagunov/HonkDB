// The window that gives a collection or one of its fields another name. It shows what gets the new name
// with it, and what keeps the old one, and then asks.

import { make, plural } from "./ui.js";
import { canMake } from "./collection.js";
import { askInSteps, stillThere } from "./confirm.js";

/** Says if the page offers another name. An older database server cannot do this. */
export function canRename(schema, collection) {
  const has = (name) => schema.changes.includes(name);
  return canMake(schema) && schema.canWrite(collection) && has("rename_field") && has("rename_collection");
}

const oldName = ({ collection, field }) => field ?? collection;

/** Says an error of the server in the words of the form. */
function explain(error, [change]) {
  if (!change) return error;
  // The server adds the place of the change and that nothing was saved. Here is only one change.
  const message = error.message.replace(/^change 1: /, "").replace(/; nothing was saved$/, "");
  const say = (message, hint = error.hint) => Object.assign(new Error(message), { status: error.status, code: error.code, hint });
  if (error.code === "name_retired") {
    return say(`The name ${change.to} was used before, and programs can still use it.`, "Choose another name.");
  }
  if (error.code === "same_name") return say(`${oldName(change)} has this name already.`, "Write another name.");
  if (error.code === "owner_only") {
    return say(message.replace(/^only/, "Only"),
      "The owner can rename it with the lobster command or in the desktop app.");
  }
  return error;
}

/** Asks for the new name. `done(change)` follows after the server saved it, and `refresh()` when another person was faster. */
export function askRename(schema, collection, done, refresh) {
  const { computed = [] } = schema.collections.find(({ name }) => name === collection);
  const fields = [...schema.fields(collection), ...computed].map(({ name }) => name);
  // A field has always a name, so the empty value is free for the collection.
  const what = make("select", { id: "rename-what" }, make("option", { value: "", textContent: `The collection ${collection}` }),
    ...fields.map((name) => make("option", { value: name, textContent: name })));
  const to = make("input", { id: "rename-to", type: "text", required: true, autocomplete: "off", spellcheck: false });
  to.setAttribute("autocapitalize", "off");

  const describe = ([{ field, to }], answer) => {
    const { rules_changed: rules, links_changed: links } = answer.renamed[0];
    const lines = [
      ...(links ? [`${plural(links, "link field")} ${links === 1 ? "gets" : "get"} the new name.`] : []),
      ...(rules ? [`${plural(rules, "saved rule")} ${rules === 1 ? "gets" : "get"} the new name.`] : []),
      "Records do not change."];
    return [
      make("p", {}, field ? `The field ${field} of ${collection} gets the name ` : `The collection ${collection} gets the name `,
        make("strong", { textContent: to }), "."),
      make("ul", {}, ...lines.map((textContent) => make("li", { textContent }))),
      make("p", { className: "stale", textContent: "Programs, import recipes, published frames and saved queries keep the old name "
        + "and get an error. Correct them yourself. The messages of checks also keep it." }),
      ...(answer.older_versions ? [make("p", { className: "note", textContent: "This is the first old name in the file. "
        + "LobsterDB 0.2.0 and older cannot open the file afterwards." })] : []),
      make("p", { className: "note", textContent: "Nothing is saved yet." })];
  };

  askInSteps({ id: "rename", title: `Rename in ${collection}`, action: "Save the new name",
    parts: [make("p", { className: "note", textContent: "Links and saved rules get the new name too. Records do not change." }),
      make("label", { htmlFor: "rename-what", textContent: "Rename" }), what,
      make("label", { htmlFor: "rename-to", textContent: "New name" }), to],
    changes: () => {
      const change = { collection, to: to.value.trim() };
      return [what.value ? { op: "rename_field", ...change, field: what.value } : { op: "rename_collection", ...change }];
    },
    check: stillThere(schema, collection, refresh), describe, explain, isRepeated: true,
    name: ([change]) => `The new name ${change.to} for ${oldName(change)}`,
    done: ([change]) => done(change) });
  to.focus();
}
