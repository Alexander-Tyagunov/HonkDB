// What the page knows about the collections, and how it shows a value.

import { Requests } from "./session.js";

/** Reads the collections, their numbers of records and the time zone. */
export async function readSchema() {
  const requests = new Requests();
  // Without an answer, the page offers less, and the rest of it works.
  const changes = requests.call("/api/schema-changes").then((answer) => answer.schema_changes ?? [], () => []);
  const { collections, zone, caller } = await requests.call("/api/schema");
  return new Schema(collections, zone, caller, requests, await changes);
}

class Schema {
  #columns = new Map();
  /** All screens of one session share these. */
  #requests;

  /** `changes` are the new changes of the structure that this version of the server can make. */
  constructor(collections, zone, caller, requests, changes) {
    this.#requests = requests;
    this.changes = changes;
    this.collections = collections;
    this.zone = zone;
    this.caller = caller;
  }

  /** The stored fields of a collection, with their rules. */
  fields(collection) {
    return this.collections.find(({ name }) => name === collection)?.fields ?? [];
  }

  /** Says if the page offers an import. A person who can write can also make the first collection. */
  get canImport() {
    const { role, database_role: limits } = this.caller;
    return role !== "read" && (!limits || this.collections.some(({ access }) => access === "write"));
  }

  /** A live view has numbers of all records, so a person with a role of the database does not see the list. */
  get canSeeViews() {
    return !this.caller.database_role;
  }

  /** Says if the page shows buttons to edit. The server checks each write again. */
  canWrite(collection) {
    const access = this.collections.find(({ name }) => name === collection)?.access;
    return this.caller.role !== "read" && access === "write";
  }

  has(name) {
    return this.collections.some((collection) => collection.name === name);
  }

  /** The columns of a collection, with the computed ones: a list of names and types. */
  async columns(collection) {
    this.#requests.check();
    let columns = this.#columns.get(collection);
    if (!columns) {
      columns = this.#requests.call("/api/query", { query: `${collection} | take 0` }).then(columnsOf);
      this.#columns.set(collection, columns);
      columns.catch(() => this.#columns.delete(collection));
    }
    return columns;
  }

  /**
   * The field that names a record: `name` or `title`, or the first field when it is a text. Another
   * text, for example a status, does not identify the record.
   */
  async nameField(collection) {
    if (!this.has(collection)) return null;
    const [, ...fields] = await this.columns(collection);
    const field = fields.find(({ name }) => name === "name" || name === "title") ?? fields[0];
    return field?.type === "string" ? field.name : null;
  }
}

export function columnsOf({ columns, types }) {
  return columns.map((name, i) => ({ name, type: types[i] }));
}

export function linkTarget(type) {
  return type.startsWith("link ") ? type.slice(5) : null;
}

export function isNumber(type) {
  return ["int", "float", "decimal"].includes(type) || type.startsWith("money");
}

/** The engine cannot sort by these. */
export function hasOrder(type) {
  return type !== "json" && type !== "file";
}

const ICONS = {
  int: "hash", float: "hash", decimal: "hash", string: "text", date: "calendar", timestamp: "clock",
  appointment: "appointment", bool: "toggle", json: "braces", file: "clip", link: "link",
  choice: "list", money: "money",
};

export function typeIcon(type) {
  return ICONS[type.split(/[ (]/)[0]] ?? "text";
}

/** A choice has a dot in front of it, in the order of the list. */
export function markChoice(place, { choices }, text) {
  const at = choices ? choices.indexOf(text) : -1;
  if (at < 0) delete place.dataset.dot;
  else place.dataset.dot = at % 4;
}

const clocks = new Map();

/** The local time in a zone, with its offset. The fraction of the second stays as the server sent it. */
function localTime(text, zone) {
  const found = text.match(/^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(\.\d+)?Z$/);
  if (!found) return text;
  let clock = clocks.get(zone);
  if (!clock) {
    const two = "2-digit";
    try {
      clock = new Intl.DateTimeFormat("en-US", { timeZone: zone, hourCycle: "h23", year: "numeric",
        month: two, day: two, hour: two, minute: two, second: two, timeZoneName: "longOffset" });
    } catch {
      // This browser does not know the zone. UTC is correct everywhere.
      return text.replace("T", " ");
    }
    clocks.set(zone, clock);
  }
  const parts = clock.formatToParts(new Date(text)).map(({ type, value }) => [type, value]);
  const at = Object.fromEntries(parts);
  const offset = at.timeZoneName.slice(3) || "+00:00";
  const day = `${at.year.padStart(4, "0")}-${at.month}-${at.day}`;
  return `${day} ${at.hour}:${at.minute}:${at.second}${found[1] ?? ""}${offset}`;
}

/** The text of a value. An empty value has no text. Exact numbers stay the texts of the server. */
export function show(value, type, zone) {
  if (value === null || value === undefined) return "";
  if (type === "timestamp") return localTime(value, zone);
  if (type === "appointment") return value.replace("T", " ").replace("[", " ").replace("]", "");
  if (type === "file") return value.name;
  if (type === "json") return JSON.stringify(value);
  return String(value);
}

/** An id as a parameter of a query. It is a text in the page, and only its type makes it a number. */
export const idOf = (id) => ({ type: "int", value: String(id) });
