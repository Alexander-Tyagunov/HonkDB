// Selects the charts that say something about a collection. Each chart is the answer to a query that
// a person can open, and its title is this answer in words. The rules are those of the desktop app.

import { separated } from "./ui.js";
import { isNumber, linkTarget } from "./schema.js";
import * as table from "./table.js";
import {
  literal, monthName, monthShort, monthText, parseMonth, percent, roundStep, short, signed,
} from "./numbers.js";

/** A category with more values than this does not fit in a chart. */
const MAX_GROUPS = 40;
const TOP = 8;
const BINS = 32;
/** Bars that differ less than this say nothing. */
const LEAST_SPREAD = 1.2;
/** A smaller change of a month needs no cause. */
const LEAST_CHANGE = 0.03;
/** More queries make the page slow. */
const MAX_PATHS = 6;
const MAX_ROWS = 20_000;
const AT_ONCE = 3;
const DAYS = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];
/** The sum of a field with such a name says nothing. */
const NOT_ADDITIVE = ["price", "rate", "age", "year", "percent", "score", "lat", "lon", "zip"];

export const sentence = (text) => text.charAt(0).toUpperCase() + text.slice(1);
/** The most characters of a name, as in the names that the server makes for a plot. */
const MAX_NAME = 200;
/** Signs that nobody sees and that no name needs. Some of them change the direction of a text. */
const DROPPED = /[\u061c\u200b\u200e\u200f\u202a-\u202e\u2066-\u2069\ufeff]/g;

/** A name as a plot shows it, see `short_name` in `lobster-plot`. */
export function shortName(name) {
  const signs = [...name.replace(DROPPED, "")];
  if (name && !signs.length) return "Empty text";
  return signs.length > MAX_NAME ? `${signs.slice(0, MAX_NAME - 1).join("")}…` : signs.join("");
}

/** The name of a group in a chart. A null has no text. */
export const orEmpty = (name) => shortName(name) || "Empty";
/** The path of a linked field in words: `order placed`. */
export const plain = (path) => path.replace(/[._]/g, " ");

/** What a chart measures: the number of records, or the sum of a field. */
export class Measure {
  constructor(field = null) {
    this.field = field;
    this.name = field ? `Sum of ${field}` : "Number of records";
    this.agg = field ? `agg n = sum(${field})` : "agg n = count()";
  }
}

/**
 * The settings of the Plot page for one of the charts here. A chart that no kind of plot can show has
 * none: a change, the mean of a weekday, a share, and a table by the steps of a number.
 */
export const plotOf = (kind, x, measure, more = {}) => (
  { kind, x, y: null, bucket: null, split: null, measure: measure.field ? "sum" : "count", field: measure.field,
    order: "natural", limit: null, ...more });

/** The sum of the first amount, or the number of records. */
export function firstMeasure(columns) {
  const isAdditive = ({ name }) => name !== "id" && !NOT_ADDITIVE.some((word) => name.includes(word));
  const kinds = [(type) => type.startsWith("money"), ...["decimal", "float", "int"].map((kind) => (type) => type === kind)];
  for (const isKind of kinds) {
    const field = columns.find((column) => isKind(column.type) && isAdditive(column));
    if (field) return new Measure(field.name);
  }
  return new Measure();
}

/** Compares a field with a value. The text of the value cannot leave its quotes. */
export function equals(path, value) {
  if (value === null || typeof value === "boolean") return `${path} = ${value}`;
  return `${path} = "${String(value).replace(/\\/g, "\\\\").replace(/"/g, '\\"')}"`;
}

/** Runs the queries of one page: each one once, and only a few at the same time. */
export class Reader {
  #answers = new Map();
  #waiting = [];
  #running = 0;
  /** The first error. The other charts stay on the page. */
  failure = null;

  /** `columns` are those of `collection`, and `requests` end with the reading of the charts. */
  constructor(collection, columns, requests) {
    Object.assign(this, { collection, requests });
    // One query reads the ranges of all fields, because all of them need the same records.
    const isOfUse = ({ name, type }) => name !== "id" && (isDate(type) || isNumber(type));
    this.ranged = columns.filter(isOfUse).map(({ name }) => name);
    this.ranges = `${collection} | agg ${columns.filter(isOfUse).map(({ name, type }, i) => rangeOf(name, isDate(type), i)).join(", ")}`;
  }

  /** Returns `false` when these numbers have no finite sum. Then the page says that a chart is missing. */
  fits(numbers) {
    if (Number.isFinite(numbers.reduce((all, number) => all + Math.abs(number), 0))) return true;
    this.failure ??= new Error("Some numbers are too large to draw, so a chart is missing.");
    return false;
  }

  /** The rows, or `null` after an error or when the answer has too many rows. */
  rows(query) {
    if (!this.#answers.has(query)) this.#answers.set(query, this.#run(query));
    return this.#answers.get(query);
  }

  async #run(query) {
    if (this.#running >= AT_ONCE) await new Promise((next) => this.#waiting.push(next));
    this.#running++;
    try {
      const { rows, stats } = await this.requests.call("/api/query", { query, max_rows: MAX_ROWS });
      return stats.truncated ? null : rows;
    } catch (error) {
      if (this.requests.signal.aborted) throw error;
      this.failure ??= error;
      return null;
    } finally {
      this.#running--;
      this.#waiting.shift()?.();
    }
  }

  /** The number of values of a field, the lowest and the highest one. Of a date, they are days. */
  async range(path, isTime = false) {
    const at = this.ranged.indexOf(path);
    const [row] = (await this.rows(at < 0 ? `${this.collection} | agg ${rangeOf(path, isTime, 0)}` : this.ranges)) ?? [];
    if (!row) return null;
    const [count, low, high] = row.slice(Math.max(at, 0) * 3);
    return Number(count) ? { count: Number(count), low, high } : null;
  }

  /** The first and the last month, and whether each has only a part of its days. */
  async months(path) {
    const days = await this.range(path, true);
    if (!days) return null;
    const later = new Date(Date.parse(days.high) + 3 * 86_400_000).toISOString();
    return { first: parseMonth(days.low), last: parseMonth(days.high),
      partial: [Number(days.low.slice(-2)) > 3, parseMonth(later) === parseMonth(days.high)] };
  }
}

function rangeOf(path, isTime, i) {
  const value = isTime ? `date(${path})` : path;
  return `c${i} = count(${path}), a${i} = min(${value}), b${i} = max(${value})`;
}

/** The fields of a kind, in the collection and in the records that it links to. */
export async function pathsOf(schema, collection, isKind, requests) {
  const columns = await schema.columns(collection);
  const paths = columns.filter(({ name, type }) => name !== "id" && isKind(type)).map(({ name }) => name);
  for (const { name, type } of columns) {
    const target = linkTarget(type);
    if (!target || !schema.has(target)) continue;
    // The schema keeps its answers for all screens, so its requests do not end with this one.
    requests.check();
    const linked = await schema.columns(target);
    paths.push(...linked.filter((other) => other.name !== "id" && isKind(other.type))
      .map((other) => `${name}.${other.name}`));
  }
  return paths;
}

export const isCategory = (type) => type === "string" || type === "bool" || type.startsWith("choice");
export const isDate = (type) => type === "date" || type === "timestamp";

/**
 * The charts of a collection. `main` comes first, because it is the first on the page. Each of the
 * `parts` reads its numbers when somebody calls `load()`, and gives a chart or `null`.
 */
export async function analyse(schema, collection, measure, split, requests) {
  const columns = await schema.columns(collection);
  requests.check();
  const reader = new Reader(collection, columns, requests);
  const about = { schema, collection, columns, measure, split, reader };
  // One query for the total of all charts and for the numbers at the top.
  const { field } = measure;
  about.totals = async () => (await reader.rows(
    `${collection} | agg n = count()${field ? `, s = sum(${field}), a = avg(${field})` : ""}`))?.[0] ?? null;
  const main = table.select(about);
  const categories = await pathsOf(schema, collection, isCategory, requests);
  const links = columns.filter(({ type }) => schema.has(linkTarget(type)));
  const numbers = columns.filter(({ name, type }) => name !== "id" && isNumber(type));
  const times = columns.filter(({ type }) => isDate(type)).map(({ name }) => (
    { name, time: once(() => overTime(about, name)) }));
  const parts = [
    ...times.map(({ time }) => ({ isWide: true, load: time })),
    ...times.flatMap(({ name, time }) => [
      { load: async () => causes(about, name, categories, await time()) },
      { load: async () => ((await time()) ? weekdays(about, name) : null) },
    ]),
    ...categories.map((path) => ({ load: () => byCategory(about, path) })),
    ...links.map((link) => ({ load: () => byLink(about, link) })),
    ...links.map((link) => ({ load: () => share(about, link) })),
    ...numbers.map(({ name }) => ({ load: () => histogram(about, name) })),
  ];
  return { main, parts, reader, facts: () => facts(about, times) };
}

/** Two charts can need the same answer. */
function once(read) {
  let answer = null;
  return () => (answer ??= read());
}

async function totalOf({ measure, totals }) {
  const row = await totals();
  return Number(row?.[measure.field ? 1 : 0] ?? 0);
}

/** False when all bars are nearly equal, for example for the ids of orders. */
function hasSignal(values) {
  const [low, high] = [Math.min(...values), Math.max(...values)];
  return low < 0 || high > low * LEAST_SPREAD;
}

/** The share of the first bar in words. */
function lead(bars, total) {
  const [{ name, value }] = bars;
  const first = `${sentence(orEmpty(name))} is first, with`;
  // A share has no meaning when some values are negative.
  const isShare = total > 0 && value > 0 && bars.every((bar) => bar.value >= 0);
  if (!isShare) return `${first} ${short(value)}`;
  // Below 1%, the news is that no one is large.
  if (value / total < 0.01) return "Each one makes less than 1% of the total";
  return `${first} ${percent(value / total)} of the total`;
}

async function byCategory(about, path) {
  const { collection, measure, reader } = about;
  const query = `${collection} | group ${path} | ${measure.agg} | sort -n`;
  const rows = await reader.rows(`${query} | take ${MAX_GROUPS + 1}`);
  if (!rows || rows.length > MAX_GROUPS) return null;
  const bars = rows.map(([name, value]) => (
    { name: name === null ? "" : String(name), value: Number(value), filter: equals(path, name) }));
  const values = bars.map(({ value }) => value);
  if (bars.filter(({ name }) => name).length < 2 || !reader.fits(values) || !hasSignal(values)) return null;
  bars.length = Math.min(bars.length, TOP);
  return { kind: "bars", title: lead(bars, await totalOf(about)), what: `${measure.name} by ${plain(path)}`,
    by: plain(path), value: measure.name, query, bars, plot: plotOf("bars", path, measure, { order: "largest", limit: TOP }) };
}

async function byLink(about, { name, type }) {
  const { schema, collection, measure, reader } = about;
  reader.requests.check();
  const field = await schema.nameField(linkTarget(type));
  const group = field ? `${name}, ${name}.${field}` : name;
  const query = `${collection} | group ${group} | ${measure.agg} | sort -n | take ${TOP}`;
  const rows = await reader.rows(query);
  if (!rows || rows.length < 2) return null;
  const bars = rows.map((row) => {
    const [id, value] = [row[0], row.at(-1)];
    // Two customers can have the same name.
    const text = id === null ? "" : field && row[1] ? `${row[1]} (${id})` : `${linkTarget(type)} ${id}`;
    return { name: text, value: Number(value), filter: `${name} = ${id}` };
  });
  const values = bars.map(({ value }) => value);
  if (!reader.fits(values) || !hasSignal(values)) return null;
  return { kind: "bars", title: lead(bars, await totalOf(about)), what: `${measure.name} by ${plain(name)}, top ${TOP}`,
    by: plain(name), value: measure.name, query, bars, plot: plotOf("bars", name, measure, { order: "largest", limit: TOP }) };
}

/** The months of a date field. */
async function overTime(about, field) {
  const { collection, measure, reader } = about;
  const query = `${collection} | where ${field} != null | group t = month(${field}) | ${measure.agg}`;
  const [rows, months] = await Promise.all([reader.rows(query), reader.months(field)]);
  // More months than this do not fit on a screen, for example with one wrong year.
  if (!rows || !months || months.last - months.first < 2 || months.last - months.first >= 1200) return null;
  // A month without records has the value 0, and not no value.
  const values = new Array(months.last - months.first + 1).fill(0);
  for (const [month, value] of rows) values[parseMonth(month) - months.first] = Number(value);
  const [from, to] = [Number(months.partial[0]), values.length - Number(months.partial[1])];
  const full = values.map((_, i) => i).slice(from, to);
  if (!full.length) return null;
  const highest = full.reduce((a, b) => (values[b] >= values[a] ? b : a));
  return {
    kind: "time", by: "month", value: measure.name, query, values, first: months.first, full, highest, partial: months.partial,
    title: `${monthName(months.first + highest)} was the highest, with ${short(values[highest])}`,
    what: `${measure.name} by month of ${field}`,
    plot: plotOf("line", field, measure, { bucket: "month" }),
    columnName: (i) => monthName(months.first + i),
    filter: (i) => `month(${field}) = "${monthText(months.first + i)}"`,
  };
}

/** Which groups made the change between the last two complete months. */
async function causes({ collection, measure, reader }, field, categories, time) {
  if (!time || time.full.length < 2) return null;
  const { full, values, first } = time;
  const [before, after] = full.slice(-2);
  if (values[before] <= 0 || Math.abs(values[after] / values[before] - 1) < LEAST_CHANGE) return null;
  const months = [first + before, first + after];
  const [from, to] = months.map(monthText);
  const splits = await Promise.all(categories.slice(0, MAX_PATHS).map(async (path) => {
    const query = `${collection} | where month(${field}) >= "${from}" and month(${field}) <= "${to}" | `
      + `group m = month(${field}), c = ${path} | ${measure.agg}`;
    const groups = new Map();
    for (const [month, name, value] of (await reader.rows(query)) ?? []) {
      const group = groups.get(name) ?? groups.set(name, [0, 0]).get(name);
      group[Number(month === to)] += Number(value);
    }
    if (groups.size < 2 || groups.size > MAX_GROUPS) return null;
    const sides = [...groups.values()];
    if (!reader.fits(sides.flat())) return null;
    const sum = sides.reduce((all, [b]) => all + b, 0);
    const net = sides.reduce((all, [b, a]) => all + a - b, 0);
    // The largest difference from the change that a group would have if all changed by the same part.
    const surprise = Math.max(...sides.map(([b, a]) => Math.abs(a - b - b * net / sum)));
    return { path, query, groups, net, surprise };
  }));
  const best = splits.filter(Boolean).reduce((a, b) => (a && a.surprise >= b.surprise ? a : b), null);
  if (!best) return null;
  const { path, query, groups, net } = best;
  const order = (a, b) => (b.value - a.value) * Math.sign(net);
  // The groups with the direction of the change come first.
  let bars = [...groups].map(([name, [b, a]]) => ({ name: name === null ? "" : String(name), value: a - b,
    filter: `month(${field}) = "${to}" and ${equals(path, name)}` })).sort(order);
  const [top] = bars;
  const word = net > 0 ? "rise" : "fall";
  const [name, part] = [sentence(orEmpty(top.name)), top.value / net];
  // The other groups can go the other way together, and a share above 100% would confuse.
  const title = part <= 1
    ? `${name} made ${percent(part)} of the ${word} in ${monthName(months[1])}`
    : `${name} made the ${word} in ${monthName(months[1])}, against the others`;
  if (bars.length > TOP) {
    bars = bars.sort((a, b) => Math.abs(b.value) - Math.abs(a.value)).slice(0, TOP).sort(order);
  }
  const what = `Change of ${measure.name.toLowerCase()} from ${monthName(months[0])} to ${monthName(months[1])}, by ${plain(path)}`;
  return { kind: "changes", title, what, by: plain(path), value: `Change of ${measure.name.toLowerCase()}`, query, bars };
}

/** The mean of each day of the week. A day without records counts as zero. */
async function weekdays({ collection, measure, reader }, field) {
  const { low, high } = await reader.range(field, true);
  const [first, last] = [low, high].map((day) => Date.parse(day) / 86_400_000);
  const count = last - first + 1;
  // A short time says nothing about a week.
  if (count < 56) return null;
  const query = `${collection} | where ${field} != null | group d = weekday(${field}) | ${measure.agg} | sort d`;
  const rows = await reader.rows(query);
  if (!rows) return null;
  const counts = new Array(7).fill(Math.floor(count / 7));
  // The first day of 1970 was a Thursday.
  for (let i = 0; i < count % 7; i++) counts[(((first + 3 + i) % 7) + 7) % 7]++;
  const sums = new Array(7).fill(0);
  for (const [day, value] of rows) sums[day - 1] = Number(value);
  if (!reader.fits(sums)) return null;
  const values = sums.map((sum, i) => sum / counts[i]);
  if (Math.min(...values) < 0 || !hasSignal(values)) return null;
  const mean = sums.reduce((a, b) => a + b, 0) / count;
  const part = values.map((value) => value / mean - 1);
  // Six equal days and a quiet Sunday have no strongest day.
  const day = part.reduce((best, value, i) => (Math.abs(value) >= Math.abs(part[best]) ? i : best), 0);
  const [word, side] = part[day] > 0 ? ["strongest", "above"] : ["weakest", "below"];
  return {
    kind: "days", by: "weekday", value: `${measure.name} on a mean day`, query, values, names: DAYS, highest: day,
    title: `${DAYS[day]} is the ${word} day, ${percent(Math.abs(part[day]))} ${side} the mean`,
    what: `${measure.name} on a mean day, by weekday of ${plain(field)}`,
    filter: (i) => `weekday(${field}) = ${i + 1}`,
  };
}

/** How much of the total comes from the largest records of a link. */
async function share({ collection, measure, reader }, { name, type }) {
  const query = `${collection} | where ${name} != null | group ${name} | ${measure.agg} | sort -n`;
  const values = (await reader.rows(query))?.map((row) => Number(row[1]));
  if (!values || values.length < 20 || values.at(-1) < 0 || !reader.fits(values)) return null;
  const total = values.reduce((a, b) => a + b, 0);
  if (total <= 0) return null;
  const every = Math.ceil(values.length / 240);
  const points = [[0, 0]];
  let sum = 0;
  values.forEach((value, i) => {
    sum += value;
    if ((i + 1) % every === 0 || i + 1 === values.length) points.push([(i + 1) / values.length, sum / total]);
  });
  const fifth = at(points, 0.2);
  if (fifth < 0.3) return null;
  const target = plain(linkTarget(type));
  const of = measure.field ? `the sum of ${measure.field}` : "the number of records";
  return { kind: "share", by: `Top part of ${target} in %`, value: "Share of the total in %", query, points, of: target,
    title: `The top 20% of ${target} make ${percent(fifth)} of the total`,
    what: `Share of ${of}, from the largest of the ${target}` };
}

/** The height of a curve between its points. */
export function at(points, part) {
  const after = Math.min(Math.max(points.findIndex(([x]) => x >= part), 1), points.length - 1);
  const [a, b] = [points[after - 1], points[after]];
  return a[1] + (b[1] - a[1]) * Math.min(Math.max((part - a[0]) / (b[0] - a[0]), 0), 1);
}

/** The value at some parts of a sorted field. The server sorts, so the page never reads all values. */
export async function quantiles({ collection, reader }, path, parts) {
  const range = await reader.range(path);
  if (!range) return null;
  const { count, low, high } = range;
  const values = await Promise.all(parts.map(async (part) => {
    const place = Math.min(Math.floor(count * part), count - 1);
    const query = `${collection} | where ${path} != null | select v = ${path} | sort v | skip ${place} | take 1`;
    return Number((await reader.rows(query))?.[0]?.[0] ?? NaN);
  }));
  return values.some(Number.isNaN) ? null : { count, low: Number(low), high: Number(high), values };
}

/** The number of the step for a value. `round` with this offset rounds down. */
export function stepOf(path, start, step) {
  return `round(${path} / ${literal(step)} - ${literal(start / step + 0.499999999)}, 0)`.replace("- -", "+ ");
}

async function histogram(about, field) {
  const { collection, reader } = about;
  const isWhole = about.columns.find(({ name }) => name === field).type === "int";
  const spread = await quantiles(about, field, [0.25, 0.75]);
  if (!spread || spread.low >= spread.high) return null;
  const { low, high, values: middle } = spread;
  // A step with a part of a whole number would leave gaps between the bars.
  const step = isWhole ? Math.ceil((high - low + 1) / BINS) : roundStep(high - low, BINS);
  const start = isWhole ? low : Math.floor(low / step) * step;
  const query = `${collection} | where ${field} != null | group b = ${stepOf(field, start, step)} | agg n = count() | sort b`;
  const rows = await reader.rows(query);
  if (!rows) return null;
  const count = Math.floor((high - start) / step) + 1;
  const values = new Array(count).fill(0);
  for (const [bin, n] of rows) values[Math.min(Math.max(Number(bin), 0), count - 1)] += Number(n);
  // An id has the same number of records in each step, and that is no answer.
  if (!hasSignal(values.filter((value) => value > 0))) return null;
  return {
    kind: "steps", by: field, value: "Number of records", query, values, start, step, middle, field,
    title: `Half are between ${short(middle[0])} and ${short(middle[1])}`,
    what: `Records by ${field}`,
    plot: plotOf("histogram", field, new Measure()),
    filter: (i) => `${field} >= ${literal(start + step * i)} and ${field} < ${literal(start + step * (i + 1))}`,
  };
}

/** The numbers at the top. The sum is exact: it is the text of the server. */
async function facts(about, times) {
  const { collection, measure } = about;
  const [count, sum, mean] = (await about.totals()) ?? ["0"];
  const list = [{ name: "Records", value: separated(count), note: `in ${collection}` }];
  if (measure.field) {
    const field = measure.field;
    const half = await quantiles(about, field, [0.5]);
    if (sum && half) {
      list.push({ name: `Sum of ${field}`, value: short(Number(sum)), note: separated(sum) },
        { name: `Typical ${field}`, value: short(half.values[0]), note: `average ${short(Number(mean))}` });
    }
  }
  let time = null;
  for (const one of times) time ??= await one.time();
  if (!time || time.full.length < 2) return list;
  const last = time.full.at(-1);
  const month = (i) => time.first + i;
  for (const earlier of [last - 1, last - 12]) {
    const before = time.values[earlier];
    if (!time.full.includes(earlier) || before <= 0) continue;
    list.push({ name: `${monthShort(month(last))} since ${monthName(month(earlier))}`,
      value: signed(time.values[last] / before - 1),
      note: `${short(time.values[last])} after ${short(before)}` });
  }
  return list;
}
