// The way from the page of a database to the start page and back. The start page signs the person in, and this
// page never asks for a password then.

import { findHome } from "./session.js";
import { button } from "./ui.js";

/** The secret of this tab during its way over the start page. The storage of a tab goes away with it. */
const KEY = "honk-way";
const SECRET = /^[0-9a-f]{64}$/;

const hex = (bytes) => Array.from(new Uint8Array(bytes), (byte) => byte.toString(16).padStart(2, "0")).join("");

/**
 * Takes the code of the start page out of the address before anything else happens, so that nobody can read it
 * there. It counts only when this tab went to the start page, and one time: its secret goes away in each case.
 * `note` is what `goHome` kept.
 */
export function takeCode() {
  const mark = "#code=";
  const { hash, pathname } = location;
  if (!hash.startsWith(mark)) return null;
  history.replaceState(null, "", pathname);
  const code = hash.slice(mark.length);
  let kept = null;
  try {
    kept = JSON.parse(sessionStorage.getItem(KEY));
    sessionStorage.removeItem(KEY);
  } catch {
    // Without its secret, the code opens nothing.
  }
  const isGood = SECRET.test(code) && SECRET.test(kept?.secret);
  return isGood ? { code, secret: kept.secret, note: typeof kept.note === "string" ? kept.note : "" } : null;
}

/** Goes to the start page, which sends the browser back with a code. `note` waits in this tab. */
export async function goHome(note = "") {
  // The answer also says that the start page is there. After its end, another program can have its address.
  const { home, here } = await findHome();
  const secret = hex(crypto.getRandomValues(new Uint8Array(32)));
  const flow = hex(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(secret)));
  sessionStorage.setItem(KEY, JSON.stringify({ secret, note }));
  location.replace(`${home}#open=${here}.${flow}`);
}

/** The button for an export after 15 minutes. Only the start page can ask the person, so it opens in a new tab,
 * and this page keeps its state. `fail(error)` shows an error. */
export function allowButton(fail) {
  return button({ text: "Open the start page", look: "quiet" }, async () => {
    try {
      const { home, here } = await findHome();
      open(`${home}#allow=${here}`, "_blank", "noopener");
    } catch (error) {
      fail(error);
    }
  });
}
