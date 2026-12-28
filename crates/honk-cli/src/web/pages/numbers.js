// Round numbers and months for charts, and numbers as text. A chart needs no exact numbers: exact
// ones stay the texts of the server.

import { separated } from "./ui.js";

const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/** A number with all its digits, up to two after the point. */
export function exact(value) {
  return separated(Number.isInteger(value) ? value.toFixed(0) : value.toFixed(2));
}

/** From here on, a number with all its digits is too long for an axis. */
const WITH_EXPONENT = 1e30;

/** A number for an axis: `1.8M`, or `1.8e40`. It has three digits, so 1.06M and 1.02M do not look the same. */
export function short(value) {
  const size = Math.abs(value);
  if (size >= WITH_EXPONENT) {
    const rounded = Number(value.toPrecision(3));
    // The largest numbers would become infinite.
    return (Number.isFinite(rounded) ? rounded : value).toExponential().replace("+", "");
  }
  const [, unit, name] = [[1e9, 1e9, "B"], [1e6, 1e6, "M"], [1e4, 1e3, "k"]].find(([from]) => size >= from) ?? [];
  if (!unit) return exact(value);
  const part = value / unit;
  const text = part.toFixed(Math.abs(part) < 9.995 ? 2 : Math.abs(part) < 99.95 ? 1 : 0);
  return separated(text.includes(".") ? text.replace(/\.?0+$/, "") : text) + name;
}

/** A share as text. A small share does not become 0%. */
export function percent(part) {
  const value = part * 100;
  return `${value.toFixed(Math.abs(value) < 10 ? 1 : 0)}%`;
}

/** A change with its sign: `+12%`. */
export function signed(part) {
  return `${part >= 0 ? "+" : ""}${percent(part)}`;
}

/** A number for the text of a query, without an exponent. */
export function literal(value) {
  const text = value.toFixed(9);
  return text.includes(".") ? text.replace(/\.?0+$/, "") : text;
}

/** A distance of 1, 2 or 5 times a power of ten that gives at most `count` steps. */
export function roundStep(size, count) {
  const rough = size / Math.max(count, 1);
  const power = 10 ** Math.floor(Math.log10(rough));
  return ([1, 2, 5, 10].find((step) => step * power >= rough * 0.999) ?? 10) * power;
}

/** Round numbers from `low` to `high`, without zero. */
export function ticks(low, high, count) {
  if (!(high > low) || !Number.isFinite(high - low)) return [];
  const step = roundStep(high - low, count);
  const [first, last] = [Math.ceil(low / step - 1e-9), Math.floor(high / step + 1e-9)];
  return Array.from({ length: last - first + 1 }, (_, i) => (first + i) * step).filter((at) => at !== 0);
}

/** Reads the start of a date, such as `2025-03`, as the number of months since the year 0. */
export function parseMonth(text) {
  const [, year, month] = String(text).match(/^(\d{4,})-(\d\d)/) ?? [];
  return year ? Number(year) * 12 + Number(month) - 1 : null;
}

export function monthShort(month) {
  return MONTHS[month % 12];
}

export function monthName(month) {
  return `${monthShort(month)} ${Math.floor(month / 12)}`;
}

/** The text that `month()` gives in a query. */
export function monthText(month) {
  return `${String(Math.floor(month / 12)).padStart(4, "0")}-${String(month % 12 + 1).padStart(2, "0")}`;
}

/** The first step in months that gives at most `count` marks. */
export function monthStep(months, count) {
  const most = Math.max(count, 1);
  return [1, 2, 3, 6, 12, 24, 60, 120].find((step) => months / step < most)
    ?? Math.floor(months / most / 12) * 12 + 12;
}
