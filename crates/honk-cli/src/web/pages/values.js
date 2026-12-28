// The values for the names with a `$` in a query, and its time zone. They go to the server apart from the query,
// so a value cannot change what the query does.

import { make } from "./ui.js";

const EXAMPLE = '{"least": {"type": "decimal", "value": "99.50"}}';

/** All time zones that the browser knows. The server can know others too. */
const zones = () => ["UTC", ...(Intl.supportedValuesOf?.("timeZone") ?? []).filter((name) => name !== "UTC")];

/**
 * Adds the values and the zone to a request, which becomes the text of its JSON. The server gets the text of the
 * person, because this page would round a number with many digits.
 */
export function withValues(request, { params, zone }) {
  const text = JSON.stringify(zone ? { ...request, zone } : request);
  return params ? `${text.slice(0, -1)},"params":${params}}` : text;
}

/** The two inputs. `own` is the zone of the database. */
export class Values {
  constructor(own) {
    this.input = make("textarea", { id: "query-values", className: "code", rows: 2, spellcheck: false, autocomplete: "off", placeholder: EXAMPLE });
    this.input.setAttribute("autocapitalize", "off");
    this.zone = make("input", { id: "query-zone", type: "text", spellcheck: false, autocomplete: "off", placeholder: own });
    this.zone.setAttribute("list", "query-zones");
    this.element = make("details", { id: "query-more" }, make("summary", { textContent: "Values and time zone" }),
      make("label", { htmlFor: "query-values", textContent: "Values for the names with a $, as JSON" }), this.input,
      make("label", { htmlFor: "query-zone", textContent: `Time zone of this query. Without one, it is ${own}` }), this.zone,
      make("datalist", { id: "query-zones" }, ...zones().map((value) => make("option", { value }))));
  }

  /** Opens the inputs when the query has a name that needs a value. */
  look(query) {
    if (query.includes("$") && !this.input.value.trim()) this.element.open = true;
  }

  /** Puts the values of a citation in the input. The zone of a citation is the one of the database. */
  set(params) {
    this.input.value = params;
    this.zone.value = "";
    this.element.open = Boolean(params);
  }

  /** The values as the text of a JSON object, or nothing. Throws when the text is something else. */
  read() {
    const params = this.input.value.trim();
    const zone = this.zone.value.trim();
    if (!params) return { params, zone };
    let json = null;
    try {
      json = JSON.parse(params);
    } catch {
      // The message below is for this too.
    }
    if (json === null || typeof json !== "object" || Array.isArray(json)) {
      this.element.open = true;
      throw Object.assign(new Error("The values are not a JSON object."), { hint: `For example ${EXAMPLE}` });
    }
    return { params, zone };
  }
}
