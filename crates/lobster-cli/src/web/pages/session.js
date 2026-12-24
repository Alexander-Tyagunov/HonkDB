// The session of the page. The proof is only in this module, and never in the storage of the browser.
// The browser stores one private key for this address, and no script can read it.

const PURPOSE = "lobster web: continue a session";
const ALGORITHM = { name: "ECDSA", namedCurve: "P-256" };
// The server refuses a proof after 15 minutes. The page gets a new one before that.
const RENEW = 13 * 60 * 1000;
// A page that nobody touches asks this often if its session is over.
const LOOK_AGAIN = 60 * 1000;
let proof = "";
let proofStart = 0;
let renewal = null;
/** The key during a sign-out that the server did not confirm yet. */
let leaving = null;
/** A sign-out started, and the server did not confirm it yet. */
let isEnding = false;
/** Stops with the session. An answer for an earlier session never reaches a screen. */
let current = new AbortController();
/** The last time that the server knew this session. */
let known = 0;
/** All tabs of this address. They share one session, so its end must reach each of them. */
const tabs = new BroadcastChannel("lobster-session");
let isLost = false;
let isLeaving = false;
addEventListener("pagehide", () => (isLeaving = true));
addEventListener("pageshow", () => (isLeaving = false));

export class Failure extends Error {
  constructor(status, answer) {
    super(answer?.error?.message ?? "The web server does not answer. Is it running?");
    this.status = status;
    this.code = answer?.error?.code;
    this.hint = answer?.error?.hint;
    this.start = answer?.error?.start;
    this.end = answer?.error?.end;
  }
}

/** The server is gone. The page sends nothing more: another program can have the port now. */
function lose(wasWrite) {
  if (!isLost && !isLeaving) {
    isLost = true;
    proof = "";
    dispatchEvent(new CustomEvent("lobster-lost", { detail: { wasWrite } }));
  }
  return new Failure(0);
}

/** Sends a request. A `Blob` goes out as it is, and `isWrite` marks one that can save something. */
async function send(path, body, signal, session) {
  if (isLost) throw new Failure(0);
  const isFile = body instanceof Blob;
  const isWrite = path === "/api/write" || Boolean(body.isWrite);
  let answer;
  try {
    answer = await fetch(path, {
      method: "POST",
      headers: {
        "Content-Type": isFile ? "application/octet-stream" : "application/json",
        "X-Lobster-Proof": proof,
      },
      body: isFile ? body : JSON.stringify(body),
      cache: "no-store",
      redirect: "error",
      // A write goes on: without its answer, nobody knows if the server saved it.
      signal: isWrite ? signal : AbortSignal.any([session, signal].filter(Boolean)),
    });
  } catch (error) {
    // The page stopped this request, for example because a newer one replaces it.
    if (signal?.aborted || session.aborted) throw error;
    throw lose(isWrite);
  }
  // This address belongs to an earlier start of the program.
  if (answer.status === 421) throw lose(isWrite);
  if (!answer.ok) {
    throw new Failure(answer.status, await answer.json().catch(() => null));
  }
  return answer;
}

/** The answer can arrive after the end of the session that asked. Then nobody gets it. */
async function read(path, body, signal, kind = "json", session = current.signal) {
  try {
    const content = await (await send(path, body, signal, session))[kind]();
    checkOpen(session);
    signal?.throwIfAborted();
    return content;
  } catch (error) {
    checkOpen(session);
    throw error;
  }
}

function checkOpen(session) {
  if (session.aborted) throw new Failure(401, { error: { message: "This session is over." } });
}

/** Sends a request of a person who is signed in. Returns the answer: "json", "text" or "blob". */
export function call(path, body = {}, signal, kind) {
  return ask(path, body, signal, kind, current.signal);
}

/**
 * The requests of one screen. Make one with the screen, ask only with its `call`, and `stop()` it with
 * the screen. After that, or after the end of the session, it sends nothing and gives no answer.
 * For a write, use the function `call`: its answer matters also when the screen is gone.
 */
export class Requests {
  #end = new AbortController();
  #session = current.signal;
  /** Stops with the screen or with the session. */
  signal = AbortSignal.any([this.#end.signal, this.#session]);

  /** Use this between two steps that wait: it throws when the screen is gone. */
  check() {
    this.signal.throwIfAborted();
  }

  async call(path, body = {}, signal = null, kind = "json") {
    this.check();
    const both = AbortSignal.any([this.signal, signal].filter(Boolean));
    return ask(path, body, both, kind, this.#session);
  }

  stop() {
    this.#end.abort();
  }
}

async function ask(path, body, signal, kind, session) {
  if (performance.now() - proofStart > RENEW) await resume();
  let content;
  try {
    checkOpen(session);
    content = await read(path, body, signal, kind, session);
  } catch (error) {
    // After a sleep of the computer, the proof can be too old. The server did nothing yet, so the
    // request can go out again, also a write.
    if (session.aborted || !(error instanceof Failure) || error.status !== 401) throw error;
    const isBack = await resume();
    checkOpen(session);
    if (!isBack) {
      if (!isEnding) dispatchEvent(new CustomEvent("lobster-signed-out", { detail: error }));
      throw error;
    }
    content = await read(path, body, signal, kind, session);
  }
  known = performance.now();
  return content;
}

/** Drops all that runs for the session of this page. */
function stopSession() {
  current.abort();
  current = new AbortController();
  renewal = null;
}

tabs.onmessage = ({ data }) => {
  if (data === "alive") known = performance.now();
  if (data === "alive" || isEnding) return;
  stopSession();
  proof = "";
  dispatchEvent(new CustomEvent("lobster-other-tab", { detail: data }));
};

/**
 * Asks if the session is over, so that its data does not stay on a page that nobody touches. The
 * server does not count this as a use. One tab asks for all of them.
 */
async function look() {
  if (!proof || isLost || isEnding) return;
  const session = current.signal;
  try {
    await read("/api/challenge", {});
    known = performance.now();
    tabs.postMessage("alive");
  } catch (error) {
    if (session.aborted || error.status !== 401) return;
    dispatchEvent(new CustomEvent("lobster-signed-out", { detail: error }));
  }
}
setInterval(() => performance.now() - known > LOOK_AGAIN * 0.9 && look(), LOOK_AGAIN);
document.addEventListener("visibilitychange", () => document.visibilityState === "visible" && look());
addEventListener("pageshow", ({ persisted }) => persisted && look());

/** Gets a new proof for the session. Returns false when the person must sign in. */
export function resume() {
  if (!renewal) {
    const mine = renew().finally(() => renewal === mine && (renewal = null));
    renewal = mine;
  }
  return renewal;
}

async function renew() {
  const session = current.signal;
  try {
    const { challenge } = await read("/api/challenge", {});
    const key = leaving ?? (await stored((keys) => keys.get("browser"), "readonly"));
    if (!key) return false;
    const text = new TextEncoder().encode(`${PURPOSE}\n${location.origin}\n${challenge}`);
    const signature = await crypto.subtle.sign({ name: "ECDSA", hash: "SHA-256" }, key, text);
    ({ proof } = await read("/api/resume", { challenge, signature: hex(signature) }, undefined, "json", session));
    known = proofStart = performance.now();
    return true;
  } catch (error) {
    // The person must know why the session ended when another program changed the cookies.
    const isExpected = error.status === 401 && error.code !== "cookies_changed";
    if (error instanceof Failure && !isExpected) throw error;
    return false;
  }
}

/** Says if this browser has all that a session needs. Nothing replaces a missing part. */
export function canSignIn() {
  return isSecureContext && Boolean(globalThis.crypto?.subtle && globalThis.indexedDB);
}

/** Makes a new key and signs in. Without a place for the key, there is no sign-in. */
export async function signIn(name, password) {
  stopSession();
  const pair = await crypto.subtle.generateKey(ALGORITHM, false, ["sign"]);
  await stored((keys) => keys.put(pair.privateKey, "browser"), "readwrite");
  const browser = hex(await crypto.subtle.exportKey("raw", pair.publicKey));
  const answer = await read("/api/sign-in", { name, password, browser });
  proof = answer.proof;
  known = proofStart = performance.now();
  // The cookie of another person can be new now, so no tab may go on with the data of the last one.
  tabs.postMessage("started");
  return answer.name;
}

/**
 * Ends the session on the server. Without its confirmation, this throws, and the page can call it
 * again: the key leaves the storage at once, and stays in the memory of this page until then.
 */
export async function signOut() {
  // At another try, a tab can have a new session already. Its key and its data stay.
  if (!isEnding) {
    isEnding = true;
    stopSession();
    tabs.postMessage("left");
    leaving = (await stored((keys) => keys.get("browser"), "readonly").catch(() => null)) ?? null;
    await removeKey();
  }
  try {
    await call("/api/sign-out");
  } catch (error) {
    // The server does not know this session any more, so it is over.
    if (!(error instanceof Failure) || error.status !== 401) throw error;
  }
  proof = "";
  leaving = null;
  isEnding = false;
}

/** Removes the key and the proof of this browser. */
export async function forget() {
  stopSession();
  proof = "";
  leaving = null;
  isEnding = false;
  await removeKey();
}

/** The session is over on the server. This tells all tabs at once. */
export function endAll() {
  tabs.postMessage("ended");
  return forget();
}

async function removeKey() {
  await new Promise((resolve) => {
    const request = indexedDB.deleteDatabase("lobster");
    request.onsuccess = request.onerror = request.onblocked = resolve;
  });
}

function hex(buffer) {
  return Array.from(new Uint8Array(buffer), (byte) => byte.toString(16).padStart(2, "0")).join("");
}

function stored(work, mode) {
  return new Promise((resolve, reject) => {
    const open = indexedDB.open("lobster", 1);
    open.onupgradeneeded = () => open.result.createObjectStore("keys");
    open.onerror = () => reject(open.error);
    open.onsuccess = () => {
      const change = open.result.transaction("keys", mode);
      const request = work(change.objectStore("keys"));
      change.oncomplete = () => {
        open.result.close();
        resolve(request.result);
      };
      change.onabort = () => {
        open.result.close();
        reject(change.error);
      };
    };
  });
}
