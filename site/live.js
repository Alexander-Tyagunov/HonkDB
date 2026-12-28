// Shows the public versions and the result of the automatic tests, which packaging/website/status collects.
// Each place has a text of its own, so nothing is missing when this script or the answer is.

const VERSION = /^\d{1,5}\.\d{1,5}\.\d{1,5}$/;

function isNewer(version, other) {
  const old = other.split(".");
  return version.split(".").reduce((found, part, i) => found || part - old[i], 0) > 0;
}

/** The text for one place, and nothing when its own text must stay. */
function words(place, found) {
  const [name, built] = place.split(" ");
  const value = (key) => (key === "tests" ? /^(passing|failing)$/ : VERSION).test(found[key]?.value) ? found[key].value : null;
  if (name === "passing") return value("tests") === "passing" ? ", tests passing" : null;
  if (name === "newer") {
    const release = value("release");
    return release && isNewer(release, built) ? ` Version ${release} is out too: the page Status has its address.` : null;
  }
  if (name === "checked") {
    const times = Object.values(found).map((entry) => entry.at).filter(Number.isFinite);
    const day = new Intl.DateTimeFormat("en-GB", { dateStyle: "long", timeStyle: "short" });
    return times.length ? `Last check: ${day.format(Math.max(...times))}, in your time.` : null;
  }
  return value(name);
}

async function show() {
  const places = document.querySelectorAll("[data-live]");
  if (!places.length) return;
  try {
    const answer = await fetch("/status.json", { priority: "low" });
    if (!answer.ok) return;
    const found = await answer.json();
    for (const place of places) {
      const text = words(place.dataset.live, found);
      if (text) place.textContent = text;
    }
  } catch {
    // The texts of the page stay.
  }
}

// The rest of the page comes first.
if (document.readyState === "complete") show();
else addEventListener("load", show, { once: true });
