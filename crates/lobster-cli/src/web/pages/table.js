// The first chart: a table of two things that split the records. The page shows it flat or in 3D, and
// both use the same numbers.

import { equals, isCategory, isDate, orEmpty, pathsOf, plain, plotOf, quantiles, sentence, stepOf } from "./analysis.js";
import { isNumber } from "./schema.js";
import { literal, monthName, monthShort, monthStep, monthText, parseMonth, roundStep, short } from "./numbers.js";

/** More rows hide each other in 3D. */
const MAX_ROWS = 7;
/** A field with more values is a name and not a category. */
const MAX_VALUES = 12;
const MAX_MONTHS = 24;
const STEPS = 18;

/**
 * Selects the two things that split the records best. The split with the most rows says the most. With
 * `about.split`, the person selected the field for the rows.
 */
export async function select(about) {
  const { schema, collection, reader } = about;
  const [all, dates, numbers] = await Promise.all(
    [isCategory, isDate, isNumber].map((isKind) => pathsOf(schema, collection, isKind, reader.requests)));
  const rows = about.split ? all.filter((path) => path === about.split) : all;
  for (const date of dates.slice(0, 2)) {
    const tables = await Promise.all(rows.slice(0, 4).map((row) => byMonth(about, date, row)));
    const best = tables.filter(Boolean).reduce((a, b) => (a && a.names.length >= b.names.length ? a : b), null);
    if (best) return best;
  }
  for (const number of numbers.filter((path) => !path.includes(".")).slice(0, 3)) {
    for (const row of rows.slice(0, 3)) {
      const table = await byStep(about, number, row);
      if (table) return table;
    }
  }
  return null;
}

async function byMonth({ collection, measure, reader }, date, row) {
  const months = await reader.months(date);
  if (!months) return null;
  const last = months.last - Number(months.partial[1]);
  const first = Math.max(months.first + Number(months.partial[0]), last - MAX_MONTHS + 1);
  if (last - first < 3) return null;
  const query = `${collection} | group t = month(${date}), c = ${row} | ${measure.agg}`;
  const cells = (await reader.rows(query))
    ?.map(([month, name, value]) => [(parseMonth(month) ?? -1) - first, name, Number(value)]);
  return build(reader, cells, last - first + 1, {
    row, query, by: "month", value: measure.name, what: `${measure.name} by ${plain(date)} and ${plain(row)}. Whole months only`,
    place: (c) => `in ${monthName(first + c)}`,
    name: (c) => monthName(first + c),
    filter: (c) => `month(${date}) = "${monthText(first + c)}"`,
    marks: (count) => monthMarks(first, last - first + 1, count),
    // The Plot page has all months, and also the ones with a part of their days.
    plot: plotOf("heatmap", date, measure, { bucket: "month", split: row }),
  });
}

async function byStep(about, number, row) {
  const { collection, measure, reader } = about;
  // A few very high values must not press all others into one step.
  const spread = await quantiles(about, number, [0.99]);
  if (!spread || spread.values[0] <= spread.low) return null;
  const high = spread.values[0];
  const step = roundStep(high - spread.low, STEPS);
  const start = Math.floor(spread.low / step) * step;
  const count = Math.min(Math.floor((high - start) / step) + 1, STEPS * 2);
  if (count < 4) return null;
  // The sum of a number for steps of the same number says nothing.
  const [agg, name] = measure.field === number ? ["agg n = count()", "Number of records"] : [measure.agg, measure.name];
  const query = `${collection} | where ${number} != null | group b = ${stepOf(number, start, step)}, c = ${row} | ${agg}`;
  const cells = (await reader.rows(query))?.map(([bin, category, value]) => [Number(bin), category, Number(value)]);
  const from = (c) => start + step * c;
  const range = (c) => `${short(from(c))} to ${short(from(c + 1))}`;
  return build(reader, cells, count, {
    row, query, by: plain(number), value: name, what: `${name} by ${plain(number)} and ${plain(row)}. The highest 1% is not here`,
    place: (c) => `at ${plain(number)} ${range(c)}`,
    name: range,
    filter: (c) => `${number} >= ${literal(from(c))} and ${number} < ${literal(from(c + 1))}`,
    marks: (most) => stepMarks(number, start, step, count, most),
  });
}

function build(reader, cells, count, { row, query, by, value, what, place, name, filter, marks, plot }) {
  const rows = new Map();
  for (const [column, category, number] of cells ?? []) {
    if (number < 0) return null;
    if (column < 0 || column >= count) continue;
    const values = rows.get(category) ?? rows.set(category, new Array(count).fill(0)).get(category);
    values[column] += number;
  }
  if (rows.size < 2 || rows.size > MAX_VALUES) return null;
  if (![...rows.values()].every((numbers) => reader.fits(numbers))) return null;
  const sum = (values) => values.reduce((a, b) => a + b, 0);
  const sorted = [...rows].sort((a, b) => sum(b[1]) - sum(a[1])).slice(0, MAX_ROWS);
  const names = sorted.map(([category]) => (category === null ? "" : String(category)));
  const values = sorted.map(([, numbers]) => numbers);
  const max = Math.max(...values.flat());
  if (max <= 0) return null;
  const r = values.findIndex((numbers) => numbers.includes(max));
  const highest = [r, values[r].indexOf(max)];
  const [top, peak, where] = [orEmpty(names[0]), orEmpty(names[r]), place(highest[1])];
  const title = r === 0 ? `${top} leads, with its peak ${where}` : `${top} leads, but the peak is ${peak} ${where}`;
  return {
    kind: "table", title: sentence(title), what, by, value, split: plain(row), query, names, values, max, highest, marks, plot,
    totals: values.map(sum), columnName: name,
    filter: (r, c) => `${filter(c)} and ${equals(row, sorted[r][0])}`,
  };
}

/** The marks of months: the place, in columns, and the text. */
export function monthMarks(first, count, most) {
  const every = monthStep(count, most);
  const marks = [];
  for (let c = 0; c < count; c++) {
    const month = first + c;
    if (month % every === 0) marks.push([c + 0.5, month % 12 === 0 || !marks.length ? monthName(month) : monthShort(month)]);
  }
  return marks;
}

/** The marks between steps of a number. The first one has the name of the field. */
export function stepMarks(field, start, step, count, most) {
  const every = Math.max(Math.ceil(count / Math.min(Math.max(most, 1), 9)), 1);
  const marks = [];
  for (let c = 0; c <= count; c += every) {
    marks.push([c, c ? short(start + step * c) : `${plain(field)} ${short(start)}`]);
  }
  return marks;
}
