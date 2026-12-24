// The rows of a large result. The page asks only for the parts that a person looks at.

import { call } from "./session.js";

const PAGE = 200;
/** 12,000 rows. The memory of the tab does not grow with the collection. */
const MAX_PAGES = 60;

/** The rows of a query, by their position. */
export class Rows {
  length = 0;
  /** Called when more rows are there, and when a request failed. */
  onChange = () => {};
  onError = () => {};
  /** Called when two parts of the list come from different times. */
  onStale = () => {};
  /** The sign of the first part, which is another one after a change of the data. */
  #state;
  #isChecking = false;
  #isUnchecked = false;
  /** The pages, the one that was used last at the end. */
  #pages = new Map();
  #requests = new Map();
  #isStopped = false;

  /** `query` has the filter and the order, and `select` the columns. */
  constructor(query, select) {
    this.query = query;
    this.select = select;
  }

  /** Reads the number of rows and the first ones. */
  async start() {
    const count = call("/api/query", { query: `${this.query} | agg n = count()` });
    const [{ rows }] = await Promise.all([count, this.#load(0)]);
    this.length = Number(rows[0][0]);
  }

  /** Returns a row, or `undefined` when it is not there yet. */
  get(index) {
    return this.#pages.get(Math.floor(index / PAGE))?.[index % PAGE];
  }

  /** Asks for the rows from `first` to `last`, and stops the requests for others. */
  want(first, last) {
    const from = Math.floor(first / PAGE);
    const to = Math.floor(last / PAGE);
    for (const [page, request] of this.#requests) {
      if (page < from || page > to) {
        // A person can come back to this page before the request has ended.
        this.#requests.delete(page);
        request.abort();
      }
    }
    for (let page = from; page <= to; page++) {
      const rows = this.#pages.get(page);
      if (rows) {
        this.#pages.delete(page);
        this.#pages.set(page, rows);
      } else if (!this.#requests.has(page)) {
        this.#load(page).then(() => this.onChange(), (error) => {
          if (error.name !== "AbortError") this.onError(error);
        });
      }
    }
  }

  stop() {
    this.#isStopped = true;
    for (const request of this.#requests.values()) request.abort();
  }

  #read(page, signal) {
    const query = `${this.query} | skip ${page * PAGE} | take ${PAGE} | select ${this.select}`;
    return call("/api/query", { query }, signal);
  }

  async #load(page) {
    const request = new AbortController();
    this.#requests.set(page, request);
    try {
      const { rows, state } = await this.#read(page, request.signal);
      if (this.#isStopped) return;
      this.#pages.set(page, rows);
      if (this.#pages.size > MAX_PAGES) this.#pages.delete(this.#pages.keys().next().value);
      if (page === 0) this.#compare(state);
      else this.#check();
    } finally {
      if (this.#requests.get(page) === request) this.#requests.delete(page);
    }
  }

  /** Asks for the first part again after another one came. Only the same query has the same sign, so
   * the parts themselves cannot be compared. One request is enough for all parts before it. */
  async #check() {
    this.#isUnchecked = true;
    if (this.#isChecking) return;
    this.#isChecking = true;
    try {
      while (this.#isUnchecked && this.#state && !this.#isStopped) {
        this.#isUnchecked = false;
        this.#compare((await this.#read(0)).state);
      }
    } catch {
      // The list stays correct as far as it goes, and the next part asks again.
    } finally {
      this.#isChecking = false;
    }
  }

  /** A person with a role of the database gets no sign. */
  #compare(state) {
    this.#state ??= state;
    if (state === this.#state || this.#isStopped) return;
    this.#state = null;
    this.onStale();
  }
}

/** The rows of an answer that is complete. */
export class FixedRows {
  constructor(rows) {
    this.rows = rows;
    this.length = rows.length;
  }

  get(index) {
    return this.rows[index];
  }

  want() {}

  stop() {}
}
