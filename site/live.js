// Shows the public versions and the result of the automatic tests, which packaging/website/status collects.
// Each place has a text of its own, so nothing is missing when this script or the answer is.

const PARTS = {
  release: "HonkDB", tests: "the tests", docker: "the Docker image", python: "Python", javascript: "JavaScript", go: "Go", java: "Java", rust: "Rust",
};
const VERSION = /^\d{1,5}\.\d{1,5}\.\d{1,5}$/;

function isNewer(version, other) {
  const old = other.split(".");
  return version.split(".").reduce((found, part, i) => found || part - old[i], 0) > 0;
}

/** The new text for one place, and nothing when its text must stay. */
function words(place, text, found) {
  const [name, built] = place.split(" ");
  const value = (key) => (key === "tests" ? /^(passing|failing)$/ : VERSION).test(found[key]?.value) ? found[key].value : null;
  if (name === "passing") return value("tests") === "passing" ? ", and the newest source code passes its tests" : null;
  if (name === "newer") {
    const release = value("release");
    return release && isNewer(release, built) ? ` Version ${release} is out too: the page Status has its address.` : null;
  }
  if (name === "checked") {
    const times = Object.values(found).map((entry) => entry.at).filter(Number.isFinite);
    const day = new Intl.DateTimeFormat("en-GB", { dateStyle: "long", timeStyle: "short" });
    if (!times.length) return null;
    const missing = Object.keys(PARTS).filter((key) => !value(key)).map((key) => PARTS[key]);
    const rest = missing.length ? ` There is no answer yet for ${new Intl.ListFormat("en-GB").format(missing)}, so you see what was right on the day of this page.` : "";
    return `Last check: ${day.format(Math.max(...times))}, in your time.${rest}`;
  }
  if (name === "tests") return value(name);
  // A source can be silent since a time before this page, so an older version never replaces the one of the page.
  const version = value(name);
  return version && isNewer(version, text) ? version : null;
}

async function show() {
  const places = document.querySelectorAll("[data-live]");
  if (!places.length) return;
  try {
    const answer = await fetch("/status.json", { priority: "low" });
    if (!answer.ok) return;
    const found = await answer.json();
    for (const place of places) {
      const text = words(place.dataset.live, place.textContent, found);
      if (text) place.textContent = text;
    }
  } catch {
    // The texts of the page stay.
  }
}

// The rest of the page comes first.
if (document.readyState === "complete") show();
else addEventListener("load", show, { once: true });
