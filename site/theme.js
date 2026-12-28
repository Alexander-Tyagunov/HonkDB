// Runs before the first paint on every page. It uses the theme that the visitor chose, and without a choice the one of
// the system. Without this script the page follows the system too.
{
  const root = document.documentElement;
  const NAMES = { system: "System", light: "Light", dark: "Dark" };
  const written = new Map(); // The media of each element as the page has it.
  let choice = "system";
  try {
    choice = known(localStorage.getItem("theme"));
  } catch {
    // Without storage, the choice is valid until the next page.
  }

  /** Another script or an old version can store another word, and then the system counts. */
  function known(name) {
    return name === "light" || name === "dark" ? name : "system";
  }

  function use(name) {
    choice = name;
    if (name === "system") delete root.dataset.theme;
    else root.dataset.theme = name;
    document.querySelector("meta[name=color-scheme]").content = name === "system" ? "dark light" : name;
    show();
    dispatchEvent(new Event("themechange"));
  }

  /** The pictures and the color of the browser's bar ask for the theme of the system, so a choice changes the question. */
  function show() {
    for (const element of document.querySelectorAll("meta[media], source[media]")) {
      if (!written.has(element)) written.set(element, element.media);
      const media = written.get(element);
      element.media = choice === "system" ? media : media.includes(choice) ? "all" : "not all";
    }
  }

  function makeControl() {
    const label = document.createElement("label"), select = document.createElement("select");
    label.className = "theme";
    select.setAttribute("aria-label", "Theme");
    for (const [name, text] of Object.entries(NAMES)) select.append(new Option(text, name));
    select.value = choice;
    select.addEventListener("change", () => {
      use(select.value);
      try {
        if (choice === "system") localStorage.removeItem("theme");
        else localStorage.setItem("theme", choice);
      } catch {
        // The choice is then valid until the next page.
      }
    });
    // Another tab of this website changed the theme.
    addEventListener("storage", (event) => {
      if (event.key !== "theme" && event.key !== null) return;
      use(known(event.newValue));
      select.value = choice;
    });
    label.append(select);
    document.querySelector("header").append(label);
    show();
  }

  use(choice);
  addEventListener("DOMContentLoaded", makeControl);
}
