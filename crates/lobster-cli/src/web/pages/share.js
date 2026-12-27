// The window that writes a chart to a file. The server makes the files from the numbers of the chart,
// and the browser only downloads them: nothing here opens a file or shows it as a page.

import { orEmpty, shortName } from "./analysis.js";
import { hideTip } from "./draw.js";
import { giveFile } from "./export.js";
import { frameForm } from "./frame.js";
import { percent, short } from "./numbers.js";
import { onCanvas, paint } from "./paint.js";
import { Requests } from "./session.js";
import { cut } from "./stage.js";
import { button, make, makeProblem, showError } from "./ui.js";
import { canBeView, newView } from "./view.js";

const KINDS = {
  png: ["Picture", "A PNG file with the colors of this window."],
  svg: ["Drawing", "An SVG file. It stays sharp at each size."],
  html: ["Web page", "A web page with the chart, its rounded numbers at the pointer and a table of them. It has no script, "
    + "and it loads nothing from the internet."],
  csv: ["Numbers", "A CSV file with one row for each number of the chart."],
  view: ["Live view", "A web page for other people that updates itself. They need its link, and no account."],
  frame: ["Live frame", ""],
};
const TYPES = { svg: "image/svg+xml", html: "text/html", csv: "text/csv" };
/** The same files of a 3D view. It has no drawing without its angle. */
const SOLID = {
  png: "A PNG file with the view from its angle in the window now.",
  html: "A web page with the 3D view, which a reader can turn, and a table of its rounded numbers. It has a script of its own, "
    + "and it loads nothing from the internet.",
  csv: KINDS.csv[1],
};

/** The numbers that one of the automatic charts shows, for `/api/plot`. */
export function shownNumbers(chart, zone) {
  const { kind, title, by, value } = chart;
  const about = { act: "shown", title, x_name: by, value_name: value, zone };
  const one = (values) => [{ name: null, values }];
  switch (kind) {
    case "table":
      return { ...about, kind: "heatmap", split_name: chart.split, groups: chart.values[0].map((_, c) => chart.columnName(c)),
        series: chart.names.map((name, r) => ({ name: orEmpty(name), values: chart.values[r] })) };
    case "time":
      return { ...about, kind: "line", series: one(chart.values), parts: chart.partial,
        groups: chart.values.map((_, i) => chart.columnName(i)) };
    case "days":
      return { ...about, kind: "bars", groups: chart.names, series: one(chart.values) };
    case "steps":
      return { ...about, kind: "bars", series: one(chart.values), groups: chart.values.map((_, i) => (
        `${short(chart.start + chart.step * i)} to ${short(chart.start + chart.step * (i + 1))}`)) };
    case "share":
      return { ...about, kind: "line", groups: chart.points.map(([x]) => percent(x)), places: chart.points.map(([x]) => x * 100),
        series: one(chart.points.map(([, y]) => y * 100)) };
    default:
      return { ...about, kind: "bars", groups: chart.bars.map(({ name }) => orEmpty(name)),
        series: one(chart.bars.map((bar) => bar.value)) };
  }
}

/** The same picture with its title above, on a canvas of its own. A view in 3D has no title of its own. */
function withTitle(picture, title) {
  const scale = devicePixelRatio || 1;
  const room = Math.round(44 * scale);
  const canvas = make("canvas", { width: picture.width, height: picture.height + room });
  const pen = canvas.getContext("2d");
  const look = getComputedStyle(document.body);
  pen.fillStyle = look.backgroundColor;
  pen.fillRect(0, 0, canvas.width, canvas.height);
  pen.drawImage(picture, 0, room);
  pen.fillStyle = look.color;
  pen.font = `600 ${16 * scale}px ${look.fontFamily}`;
  pen.textBaseline = "middle";
  pen.fillText(cut(pen, title, canvas.width - 32 * scale), 16 * scale, room / 2);
  return canvas;
}

/** A choice between a few things, with one of them pressed. */
function choices(label, list, select) {
  const buttons = Object.entries(list).map(([name, text]) => {
    const one = button({ text }, () => select(name));
    one.dataset.name = name;
    return one;
  });
  const element = make("div", { className: "tabs" }, ...buttons);
  element.setAttribute("role", "group");
  element.setAttribute("aria-label", label);
  const press = (name) => buttons.forEach((one) => one.setAttribute("aria-pressed", String(one.dataset.name === name)));
  return { element, press };
}

/**
 * Exports a chart. `job` is the request for its files, and each file is a request of its own. A view in 3D gives `view()`, which returns a
 * canvas with the picture of this moment. `life` is the signal of the screen: the dialog, its numbers
 * and its pictures end with it. `note` says what a person cannot do with this chart. `views()` opens the live views.
 */
export async function askChart(title, job, life, { view, note = "", views } = {}) {
  hideTip();
  const requests = new Requests();
  // The picture is the one that the person saw when the window opened.
  const seen = view?.();
  // Only a plot has settings with which another program can read its numbers again.
  const hasView = Boolean(views && job.plot && !seen && canBeView(job.of, job.plot));
  // A table of colors can be blocks in 3D, which only a frame shows.
  const hasFrame = job.plot && !seen && (!hasView || job.plot.kind === "heatmap");
  const frame = hasFrame ? frameForm(title, job, requests.signal, life) : null;
  if (seen) job = { ...job, is_solid: true };
  /** The same with the title of the other files, which the server made short. */
  let titled = null;
  const kinds = Object.keys(seen ? SOLID : KINDS).filter((name) => ({ frame: Boolean(frame), view: hasView })[name] ?? true);
  let files = null;
  /** A file that came with its picture, and its kind. */
  let ready = null;
  let kind = "png";
  let numbers = "shown";
  const about = make("p", {});
  const extra = make("div", {});
  const preview = make("div", { className: "preview" });
  const fields = make("p", { className: "fields", textContent: "Reading the numbers" });
  fields.setAttribute("role", "status");
  // For a file with the values of single records.
  const warning = make("p", { className: "warning", hidden: true });
  const leaving = make("div", {}, make("h3", { textContent: "These fields leave the database" }), fields, warning,
    make("p", { className: "note", textContent: "Everyone who gets the file can read them, and the rights of LobsterDB do not "
      + "protect it. A group with only one record shows the value of this record." }));
  const problem = makeProblem();
  const save = button({ name: "export", text: "Save the file", look: "main" }, () => write());
  save.disabled = true;

  const tabs = choices("Kind of file", Object.fromEntries(kinds.map((name) => [name, KINDS[name][0]])), (name) => {
    kind = name;
    draw();
  });

  /** How to put the page into another one. */
  const embedding = () => {
    const code = make("pre", { className: "code", textContent: files.embed });
    const status = make("span", { className: "note" });
    status.setAttribute("role", "status");
    const copy = button({ text: "Copy the code", look: "quiet" }, async () => {
      const isCopied = await navigator.clipboard.writeText(files.embed).then(() => true, () => false);
      status.textContent = isCopied ? "Copied" : "The browser did not permit it. Select the code and copy it.";
    });
    return [make("p", { textContent: "You cannot take back a page that you shared. Its numbers stay as they are now." }),
      make("p", { className: "note", textContent: "To show it in your own website, put the file there and use this code" }),
      code, make("div", { className: "filter" }, copy, status)];
  };

  const precision = () => {
    const option = (name, text) => {
      const input = make("input", { type: "radio", name: "numbers", value: name, checked: numbers === name });
      input.addEventListener("change", () => {
        numbers = name;
        draw();
      });
      return make("label", { className: "choice" }, input, text);
    };
    const list = [option("shown", "Rounded numbers, as the chart shows them"), option("exact", "Exact numbers")];
    if (numbers === "exact" && files.note) list.push(make("p", { className: "note", textContent: `${files.note}.` }));
    return list;
  };

  /** The form for a live view, after the first click on its name. */
  let live = null;
  const openLive = () => {
    if (live) return live;
    live = make("div", {}, make("p", { className: "note", textContent: "Reading the live views" }));
    const published = () => (cancel.firstChild.textContent = "Close");
    const open = () => {
      close();
      views();
    };
    newView({ title, of: job.of, plot: job.plot, signal: requests.signal, open, published }).then((form) => live.replaceChildren(form), (error) => {
      if (requests.signal.aborted) return;
      const place = makeProblem();
      showError(place, error);
      live.replaceChildren(place);
      live = null;
    });
    return live;
  };

  const draw = () => {
    /** These make no file here. */
    const isLive = kind === "view" || kind === "frame";
    tabs.press(kind);
    about.textContent = seen ? SOLID[kind] : KINDS[kind][1];
    preview.hidden = kind === "csv" || isLive;
    // A frame has a file without numbers, and a view shows what goes out, so the text about the fields is not for them.
    leaving.hidden = save.hidden = isLive;
    if (!files) return;
    extra.replaceChildren(...({ html: embedding, csv: precision, frame: () => [frame], view: () => [openLive()] }[kind]?.() ?? []));
  };

  /** The kind of file that the server makes for this choice. The page makes a picture and a frame itself. */
  const wanted = () => (kind === "csv" ? numbers : kind in TYPES ? kind : null);

  /** Says that the numbers are other ones now. The person sees the new ones after one click. */
  const showChange = (error) => {
    showError(problem, error);
    problem.append(button({ text: "Show the new numbers" }, async () => {
      await read(wanted());
      if (!requests.signal.aborted) save.focus();
    }));
  };

  /**
   * Reads what the person sees before the export. With `file`, this file comes in the same answer, so
   * that its numbers are those of the picture also when the data changes all the time.
   */
  const read = async (file = null) => {
    showError(problem, null);
    save.disabled = true;
    try {
      const { file: text, ...answer } = await requests.call("/api/plot", file ? { ...job, file, is_new: true } : job);
      requests.check();
      files = answer;
      ready = file ? { kind: file, text } : null;
      // The person sees the numbers that the files have, also when the data changed a moment ago.
      if (seen) {
        if (titled) titled.width = 0;
        titled = withTitle(seen, files.title);
        preview.replaceChildren(titled);
      } else preview.replaceChildren(paint({ ...files.picture, spots: [] }, files.title));
      fields.textContent = files.fields.join(", ");
      warning.textContent = files.warning ?? "";
      warning.hidden = !files.warning;
      draw();
    } catch (error) {
      if (requests.signal.aborted) return;
      // The window still has the numbers from before.
      if (files) showChange(error);
      else {
        fields.textContent = "";
        showError(problem, error);
      }
    } finally {
      save.disabled = !files;
    }
  };

  /**
   * Closes the window and stops its work in the same call. The event of a closed window comes with the
   * next picture of the browser, and a page out of sight has none. Until then, a file could still go out.
   */
  const close = () => {
    dialog.close();
    requests.stop();
  };

  /** The file as the person selected it. They can look at another kind while the page waits for it. */
  const content = async () => {
    if (kind === "png") {
      const canvas = titled ?? onCanvas(files.picture);
      const picture = await new Promise((done) => canvas.toBlob(done, "image/png"));
      if (canvas !== titled) canvas.width = 0;
      requests.check();
      if (!picture) throw new Error("The browser could not make the picture.");
      return picture;
    }
    const [file, type] = [wanted(), TYPES[kind]];
    const { file: text } = ready?.kind === file ? { file: ready.text }
      : await requests.call("/api/plot", { ...job, file, state: files.state });
    requests.check();
    return new Blob([text], { type });
  };

  const write = async () => {
    showError(problem, null);
    save.disabled = true;
    try {
      await giveFile(files.names[kind], { make: content, done: close, signal: requests.signal, life });
    } catch (error) {
      if (requests.signal.aborted) return;
      // The person must see the new numbers before they are in a file.
      if (error.code === "plot_changed") showChange(error);
      else showError(problem, error);
    } finally {
      save.disabled = !files;
    }
  };

  const cancel = button({ text: "Cancel", look: "quiet" }, close);
  const dialog = make("dialog", { className: "ask form share" },
    make("h2", { id: "share-title", textContent: "Export a chart" }),
    make("p", { className: "note", textContent: shortName(title) }), tabs.element, about, preview, extra,
    make("p", { className: "note", textContent: note, hidden: !note }), leaving, problem,
    make("footer", {}, cancel, save));
  dialog.setAttribute("aria-labelledby", "share-title");
  const end = () => {
    // The browser can hold a closed window until the next frame, and with it all that this function knows.
    files = ready = job = view = null;
    // A canvas without a size has no picture.
    for (const canvas of [seen, titled]) if (canvas) canvas.width = 0;
    dialog.replaceChildren();
    dialog.remove();
    hideTip();
  };
  // The window ends when somebody closes it, with its screen or with the session.
  requests.signal.addEventListener("abort", end, { once: true });
  // The Escape key. The browser sends this event before it closes the window.
  dialog.addEventListener("cancel", close);
  dialog.addEventListener("close", () => requests.stop());
  life.addEventListener("abort", () => requests.stop(), { once: true, signal: requests.signal });
  draw();
  if (seen) preview.append(seen);
  document.body.append(dialog);
  dialog.showModal();
  await read();
}
