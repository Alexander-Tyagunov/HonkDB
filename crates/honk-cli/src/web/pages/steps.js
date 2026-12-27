// The steps that change data on its way from or to a file, with a sentence and an example for each.

export const STEPS = {
  trim: { text: "Removes spaces at the start and the end of all texts.", example: "trim" },
  rename: { text: "Gives a column another name.", example: 'rename "Order No" to number' },
  drop: { text: "Leaves out columns.", example: "drop notes, internal_code" },
  keep: { text: "Keeps only these columns.", example: "keep name, email" },
  split: { text: "Makes several columns from one.", example: 'split name by " " into first, last' },
  join: { text: "Makes one column from several.", example: 'join street, city by ", " into address' },
  date: { text: "Reads texts as dates.", example: "date placed as day.month.year" },
  number: { text: "Reads texts such as $1,234.50 as numbers. Add \"with comma\" for 1.234,50.", example: "number total" },
  cast: { text: "Sets the type of a column.", example: "cast quantity to int" },
  replace: { text: "Replaces a value of a column.", example: 'replace status "Pd" with "paid"' },
  set: { text: "Calculates a column.", example: "set net = round(total / 1.19, 2)" },
  where: { text: "Keeps only the rows that match.", example: "where total > 0" },
  dedupe: { text: "Keeps the first of several rows with the same value.", example: "dedupe by email" },
};

/** The types that a person can choose for a column. Another one needs a step. */
export const TYPES = [
  ["string", "text"], ["int", "whole number"], ["decimal", "exact number"], ["float", "number"],
  ["money EUR", "money, EUR"], ["money USD", "money, USD"], ["money GBP", "money, GBP"],
  ["bool", "yes or no"], ["date", "date"], ["timestamp", "date and time"], ["choice", "choice"], ["json", "json"],
];
