// Selects the charts that say something about a collection. Each chart is the answer to a query that
// a person can open, and its title is this answer in words. The rules are those of the desktop app.

import { call } from "./session.js";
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
export const orEmpty = (name) => name || "Empty";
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

  constructor(signal) {
    this.signal = signal;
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
      const { rows, stats } = await call("/api/query", { query, max_rows: MAX_ROWS }, this.signal);
      return stats.truncated ? null : rows;
    } catch (error) {
      if (this.signal.aborted) throw error;
      this.failure ??= error;
      return null;
    } finally {
      this.#running--;
      this.#waiting.shift()?.();
    }
  }

  /** The first and the last day of a date field, as texts. */
  async days(collection, path) {
    const rows = await this.rows(`${collection} | agg a = min(date(${path})), b = max(date(${path}))`);
    return rows?.[0][0] ? rows[0] : null;
  }

  /** The first and the last month, and whether each has only a part of its days. */
  async months(collection, path) {
    const days = await this.days(collection, path);
    if (!days) return null;
    const [first, last] = days;
    const later = new Date(Date.parse(last) + 3 * 86_400_000).toISOString();
    return { first: parseMonth(first), last: parseMonth(last),
      partial: [Number(first.slice(-2)) > 3, parseMonth(later) === parseMonth(last)] };
  }
}

/** The fields of a kind, in the collection and in the records that it links to. */
export async function pathsOf(schema, collection, isKind) {
  const columns = await schema.columns(collection);
  const paths = columns.filter(({ name, type }) => name !== "id" && isKind(type)).map(({ name }) => name);
  for (const { name, type } of columns) {
    const target = linkTarget(type);
    if (!target || !schema.has(target)) continue;
    const linked = await schema.columns(target);
    paths.push(...linked.filter((other) => other.name !== "id" && isKind(other.type))
      .map((other) => `${name}.${other.name}`));
  }
  return paths;
}

export const isCategory = (type) => type === "string" || type === "bool" || type.startsWith("choice");
export const isDate = (type) => type === "date" || type === "timestamp";

/** The charts of a collection: `main` comes first, because it is the first on the page. */
export function analyse(schema, collection, measure, split, signal) {
  const reader = new Reader(signal);
  const about = { schema, collection, measure, split, reader };
  const main = table.select(about);
  const rest = main.then(() => others(about));
  // The caller waits for `main` first, and an error here must not count as an error without a handler.
  rest.catch(() => {});
  return { main, rest, reader };
}

async function others(about) {
  const { schema, collection, measure, reader } = about;
  const columns = await schema.columns(collection);
  const categories = await pathsOf(schema, collection, isCategory);
  const [total] = (await reader.rows(`${collection} | ${measure.agg}`))?.[0] ?? [0];
  const all = { ...about, columns, categories, total: Number(total) };
  const dates = columns.filter(({ type }) => isDate(type));
  const links = columns.filter(({ type }) => schema.has(linkTarget(type)));
  const numbers = columns.filter(({ name, type }) => name !== "id" && isNumber(type));
  const groups = await Promise.all([
    ...dates.map(({ name }) => overTime(all, name)),
    ...categories.map((path) => byCategory(all, path)),
    ...links.map((link) => byLink(all, link)),
    ...links.map((link) => share(all, link)),
    ...numbers.map(({ name }) => histogram(all, name)),
  ]);
  const charts = groups.flat().filter(Boolean);
  return { facts: await facts(all, charts.find(({ kind }) => kind === "time")), charts };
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

async function byCategory({ collection, measure, reader, total }, path) {
  const query = `${collection} | group ${path} | ${measure.agg} | sort -n`;
  const rows = await reader.rows(`${query} | take ${MAX_GROUPS + 1}`);
  if (!rows || rows.length > MAX_GROUPS) return null;
  const bars = rows.map(([name, value]) => (
    { name: name === null ? "" : String(name), value: Number(value), filter: equals(path, name) }));
  if (bars.filter(({ name }) => name).length < 2 || !hasSignal(bars.map(({ value }) => value))) return null;
  bars.length = Math.min(bars.length, TOP);
  return { kind: "bars", title: lead(bars, total), what: `${measure.name} by ${plain(path)}`, query, bars };
}

async function byLink({ schema, collection, measure, reader, total }, { name, type }) {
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
  if (!hasSignal(bars.map(({ value }) => value))) return null;
  return { kind: "bars", title: lead(bars, total), what: `${measure.name} by ${plain(name)}, top ${TOP}`, query, bars };
}

/** The months of a date field, the cause of the last change, and the days of the week. */
async function overTime(about, field) {
  const { collection, measure, reader } = about;
  const query = `${collection} | where ${field} != null | group t = month(${field}) | ${measure.agg}`;
  const [rows, months] = await Promise.all([reader.rows(query), reader.months(collection, field)]);
  // More months than this do not fit on a screen, for example with one wrong year.
  if (!rows || !months || months.last - months.first < 2 || months.last - months.first >= 1200) return null;
  // A month without records has the value 0, and not no value.
  const values = new Array(months.last - months.first + 1).fill(0);
  for (const [month, value] of rows) values[parseMonth(month) - months.first] = Number(value);
  const [from, to] = [Number(months.partial[0]), values.length - Number(months.partial[1])];
  const full = values.map((_, i) => i).slice(from, to);
  if (!full.length) return null;
  const highest = full.reduce((a, b) => (values[b] >= values[a] ? b : a));
  const time = {
    kind: "time", query, values, first: months.first, full, highest, partial: months.partial,
    title: `${monthName(months.first + highest)} was the highest, with ${short(values[highest])}`,
    what: `${measure.name} by month of ${field}`,
    filter: (i) => `month(${field}) = "${monthText(months.first + i)}"`,
  };
  return [time, await causes(about, field, time), await weekdays(about, field)];
}

/** Which groups made the change between the last two complete months. */
async function causes({ collection, measure, reader, categories }, field, { full, values, first }) {
  if (full.length < 2) return null;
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
  return { kind: "changes", title, what, query, bars };
}

/** The mean of each day of the week. A day without records counts as zero. */
async function weekdays({ collection, measure, reader }, field) {
  const days = await reader.days(collection, field);
  const [first, last] = days.map((day) => Date.parse(day) / 86_400_000);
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
  const values = sums.map((sum, i) => sum / counts[i]);
  if (Math.min(...values) < 0 || !hasSignal(values)) return null;
  const mean = sums.reduce((a, b) => a + b, 0) / count;
  const part = values.map((value) => value / mean - 1);
  // Six equal days and a quiet Sunday have no strongest day.
  const day = part.reduce((best, value, i) => (Math.abs(value) >= Math.abs(part[best]) ? i : best), 0);
  const [word, side] = part[day] > 0 ? ["strongest", "above"] : ["weakest", "below"];
  return {
    kind: "days", query, values, names: DAYS, highest: day,
    title: `${DAYS[day]} is the ${word} day, ${percent(Math.abs(part[day]))} ${side} the mean`,
    what: `${measure.name} on a mean day, by weekday of ${plain(field)}`,
    filter: (i) => `weekday(${field}) = ${i + 1}`,
  };
}

/** How much of the total comes from the largest records of a link. */
async function share({ collection, measure, reader }, { name, type }) {
  const query = `${collection} | where ${name} != null | group ${name} | ${measure.agg} | sort -n`;
  const values = (await reader.rows(query))?.map((row) => Number(row[1]));
  if (!values || values.length < 20 || values.at(-1) < 0) return null;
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
  return { kind: "share", query, points, of: target,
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
  const [row] = (await reader.rows(`${collection} | agg n = count(${path}), a = min(${path}), b = max(${path})`)) ?? [];
  const count = Number(row?.[0] ?? 0);
  if (!count) return null;
  const values = await Promise.all(parts.map(async (part) => {
    const place = Math.min(Math.floor(count * part), count - 1);
    const query = `${collection} | where ${path} != null | select v = ${path} | sort v | skip ${place} | take 1`;
    return Number((await reader.rows(query))?.[0]?.[0] ?? NaN);
  }));
  return values.some(Number.isNaN) ? null : { count, low: Number(row[1]), high: Number(row[2]), values };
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
    kind: "steps", query, values, start, step, middle, field,
    title: `Half are between ${short(middle[0])} and ${short(middle[1])}`,
    what: `Records by ${field}`,
    filter: (i) => `${field} >= ${literal(start + step * i)} and ${field} < ${literal(start + step * (i + 1))}`,
  };
}

/** The numbers at the top. The sum is exact: it is the text of the server. */
async function facts(about, time) {
  const { collection, measure, reader } = about;
  const [[count]] = (await reader.rows(`${collection} | agg n = count()`)) ?? [["0"]];
  const list = [{ name: "Records", value: separated(count), note: `in ${collection}` }];
  if (measure.field) {
    const field = measure.field;
    const [row] = (await reader.rows(`${collection} | agg s = sum(${field}), a = avg(${field})`)) ?? [];
    const half = await quantiles(about, field, [0.5]);
    if (row && half) {
      list.push({ name: `Sum of ${field}`, value: short(Number(row[0])), note: separated(row[0]) },
        { name: `Typical ${field}`, value: short(half.values[0]), note: `average ${short(Number(row[1]))}` });
    }
  }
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
