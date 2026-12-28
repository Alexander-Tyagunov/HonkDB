// A citation of a record: `#record/orders/17?fields=customer,total&at=2026-12-26T05:20:11.123Z`. It has names, an
// id and a time, and no value. It gives no access: the page shows only what this account can read anyway.

import { elapsed, clocks } from "./session.js";
import { idOf } from "./schema.js";

const MARK = "#record/";
/** The most characters of a citation, and of its text in an answer. */
const LONGEST = 512;
/** A citation from the address waits this long for a sign-in. */
const WAIT = 10 * 60 * 1000;
const LARGEST_ID = 2n ** 63n - 2n;

/** The citation from the address, until a workspace takes it. Only on the way over the start page, the storage of this
 * tab has it. */
let waiting = null;

function decoded(text) {
  try {
    return decodeURIComponent(text);
  } catch {
    return null;
  }
}

/** The time in one fixed form, or null. */
function moment(text) {
  if (!/^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d{3}Z$/.test(text)) return null;
  const time = new Date(text);
  return !Number.isNaN(time.getTime()) && time.toISOString() === text ? time.toISOString() : null;
}

/** Reads a citation, or returns null. The names can be wrong: only the schema of the person knows them. */
function read(text) {
  if (text.length > LONGEST) return null;
  const [, name, id, rest] = text.match(/^#record\/([^/?&#\s]+)\/([1-9]\d{0,18})\?([^?#\s]*)$/) ?? [];
  if (!id || BigInt(id) > LARGEST_ID) return null;
  const parts = new URLSearchParams(rest);
  if ([...parts.keys()].some((key, i, all) => !["fields", "at", "change"].includes(key) || all.indexOf(key) !== i)) return null;
  const collection = decoded(name);
  const at = moment(parts.get("at") ?? "");
  const change = parts.get("change");
  if (collection === null || !at || (change !== null && !/^\d{1,15}$/.test(change))) return null;
  return { collection, id, at, fields: parts.get("fields")?.split(",") ?? null, change: change === null ? null : Number(change) };
}

/** Takes a citation out of the address, so that it does not stay there. Returns true when there was one. */
export function takeCitation() {
  const { hash, pathname } = location;
  if (!hash.startsWith(MARK)) return false;
  history.replaceState(null, "", pathname);
  keepCitation(hash);
  return true;
}

/** The text of a citation waits for the workspace. */
export function keepCitation(text) {
  waiting = { text, citation: read(text), since: clocks() };
}

/** The text of the citation that waits, or an empty one. */
export const citationText = () => (waiting?.citation && elapsed(waiting.since) < WAIT ? waiting.text : "");

/** The citation that waits: null for a wrong one, and undefined without one. It works one time. */
export function waitingCitation() {
  const found = waiting;
  waiting = null;
  return found && elapsed(found.since) < WAIT ? found.citation : undefined;
}

/** Use this at each end of a session. */
export function forgetCitation() {
  waiting = null;
}

/** The citation in a text that a person pasted, or null. */
export function citationIn(text) {
  const [found] = text.slice(0, 2 * LONGEST).match(/#record\/[^\s()[\]]+/) ?? [];
  return found ? read(found) : null;
}

/** Says if this account can read the history. Only such an account learns if a record changed. */
export const canCompare = ({ caller }) => caller.role !== "read" && !caller.database_role;

/** The names of the cited fields that this account can read, and if these are all of them. */
export async function fieldsOf(schema, { collection, fields }) {
  const known = (await schema.columns(collection)).map(({ name }) => name).filter((name) => name !== "id");
  const names = fields ? known.filter((name) => fields.includes(name)) : known;
  return { names, isAll: !fields || fields.every((name) => known.includes(name)) };
}

/**
 * Compares the cited fields of today with the ones at the time of the citation: "same", "changed" or "unknown".
 * The page shows the time, and anyone can write a citation. So the number of the change must give the same answer as
 * the time, and a time that is still to come gives none.
 * All names in the queries come from the schema, and the time and the numbers are written again.
 */
export async function compare(schema, citation, requests) {
  const { names, isAll } = await fieldsOf(schema, citation);
  const { name } = schema.collections.find((one) => one.name === citation.collection);
  if (!canCompare(schema) || !isAll || !names.length || Date.parse(citation.at) > Date.now()) return "unknown";
  const moments = [`"${citation.at}"`, ...(citation.change === null ? [] : [`change ${citation.change}`])];
  const ask = (source) => requests.call("/api/query",
    { query: `${source} | where id = $id | select ${names.join(", ")}`, params: { id: idOf(citation.id) } });
  try {
    const all = await Promise.all([name, ...moments.map((when) => `${name} as of ${when}`)].map(ask));
    if (all.some(({ rows }) => rows.length !== 1)) return "unknown";
    const [now, ...then] = all.map(({ rows }) => JSON.stringify(rows));
    if (then.every((rows) => rows === now)) return "same";
    return then.includes(now) ? "unknown" : "changed";
  } catch {
    // The history can begin later, or the database keeps none.
    return "unknown";
  }
}
