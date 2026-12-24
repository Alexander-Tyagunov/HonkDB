// The records that link to one record: how many there are in each collection, and a way to them.

import { call } from "./session.js";
import { button, make, separated } from "./ui.js";
import { idOf } from "./schema.js";

/** Returns null when no collection that this person sees links here. `browse(collection, filter)` opens a list. */
export async function linkedFrom(schema, collection, id, browse) {
  const links = schema.collections.flatMap(({ name, fields }) => fields
    .filter(({ type }) => type === `link ${collection}`).map((field) => ({ from: name, field: field.name })));
  if (!links.length) return null;
  const entries = await Promise.all(links.map(async ({ from, field }) => {
    const query = `${from} | where ${field} = $id | agg n = count()`;
    const { rows: [[count]] } = await call("/api/query", { query, params: { id: idOf(id) } });
    // Two fields of one collection can link here, for example the payer and the receiver.
    const isOnly = links.filter((other) => other.from === from).length === 1;
    const text = `${from}${isOnly ? "" : ` (${field})`}: ${separated(count)}`;
    return make("li", {}, button({ text, look: "link" }, () => browse(from, `${field} = ${id}`)));
  }));
  return make("section", { className: "linked" }, make("h3", { textContent: "Linked from" }), make("ul", {}, ...entries));
}
