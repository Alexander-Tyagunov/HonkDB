// Prepares a live frame: a chart in the page of a website that reads new numbers again and again. This
// page publishes nothing. It downloads a file with the settings, and shows the command with which the
// owner checks and publishes it. The command checks each value again.

import { giveFile } from "./export.js";
import { button, make, makeProblem, showError } from "./ui.js";

const FORMAT = 1;
const MOST_TITLE = 120;
const REFRESH = [
  [15, "Every 15 minutes"],
  [60, "Every hour"],
  [360, "Every 6 hours"],
  [1440, "Every day"],
  [10080, "Every week"],
];

const OF_POINTS = "Each point is one record, so readers see single records.";
const OF_VALUES = "Each lowest or highest value is from one record, so readers see values of single records.";

/** The form. `job` has `of` and `plot`, as for the files of the plot. `signal` and `life` are for `giveFile`. */
export function frameForm(title, { of, plot }, signal, life) {
  const value = title.replace(/\p{Cc}/gu, "").slice(0, MOST_TITLE);
  // Without this, the browser can keep the title and offer it to the next person.
  const name = make("input", { type: "text", autocomplete: "off", maxLength: MOST_TITLE, value });
  const website = make("input", { type: "url", autocomplete: "off", spellcheck: false });
  const refresh = make("select", {}, ...REFRESH.map(([value, textContent]) => make("option", { value, textContent })));
  refresh.value = "60";
  const rounded = make("input", { type: "checkbox" });
  const blocks = make("input", { type: "checkbox" });
  const isPoints = plot.kind === "points";
  const problem = makeProblem();
  const result = make("div", { hidden: true });
  result.setAttribute("role", "status");

  const prepare = button({ text: "Prepare the file", look: "main" }, async () => {
    showError(problem, null);
    if (!name.value.trim() || !website.value.trim()) {
      showError(problem, new Error("Write a title and the address of the website."));
      return;
    }
    // The name has nothing from the database, because it is a part of the command.
    const file = `lobster-frame-${Math.floor(Date.now() / 1000)}`;
    const text = JSON.stringify({
      format: FORMAT, title: name.value, website: website.value.trim(), refresh_minutes: Number(refresh.value),
      is_rounded: rounded.checked, shows: { kind: "plot", of, plot, has_blocks: blocks.checked },
    });
    prepare.disabled = true;
    try {
      const content = () => new Blob([text], { type: "application/json" });
      await giveFile(`${file}.json`, { make: content, done: () => showCommand(file), signal, life });
    } catch (error) {
      if (!signal.aborted) showError(problem, error);
    } finally {
      prepare.disabled = false;
    }
  });

  const showCommand = (file) => {
    const command = `lobster frames publish ${file}`;
    const status = make("span", { className: "note" });
    const copy = button({ text: "Copy the command", look: "quiet" }, async () => {
      const isCopied = await navigator.clipboard.writeText(command).then(() => true, () => false);
      status.textContent = isCopied ? "Copied" : "The browser did not permit it. Select the command and copy it.";
    });
    result.replaceChildren(
      make("p", { textContent: "The file is in your folder for downloads. Check and publish it in a terminal:" }),
      make("pre", { className: "code", textContent: command }), make("div", { className: "filter" }, copy, status),
      make("p", { className: "note", textContent: "The command shows what other people will see, and asks before it publishes. "
        + "It needs a token that can only read." }));
    result.hidden = false;
  };

  const field = (text, input) => make("label", {}, text, input);
  const choice = (text, input) => make("label", { className: "choice" }, input, text);
  return make("div", { className: "frame-form" },
    make("p", { textContent: "A chart in the page of your website that reads new numbers again and again. This step publishes nothing. "
      + "It downloads a file with these settings, without numbers." }),
    make("p", { className: "note", textContent: "Live frames work only on this computer, with macOS or Linux." }),
    field("Title that other people see", name), field("The one website that can show it", website),
    make("p", { className: "note", textContent: "Write its complete address, with https. A website on this computer is localhost with http and a port." }),
    field("New numbers", refresh),
    ...(plot.kind === "heatmap" ? [choice("Show the table as blocks in 3D", blocks)] : []),
    choice("Show only two digits of each number", rounded),
    ...(isPoints ? [make("p", { className: "note", textContent: OF_POINTS })] : [
      ...(["min", "max"].includes(plot.measure) ? [make("p", { className: "note", textContent: OF_VALUES })] : []),
      make("p", { className: "note", textContent: "Groups with fewer than 5 records go into Other, or are not shown." }),
    ]),
    problem, prepare, result);
}
