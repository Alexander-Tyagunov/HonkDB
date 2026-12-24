// The session of the page. The proof is only in this module, and never in the storage of the browser.
// The browser stores one private key for this address, and no script can read it.

const PURPOSE = "lobster web: continue a session";
const ALGORITHM = { name: "ECDSA", namedCurve: "P-256" };
// The server refuses a proof after 15 minutes. The page gets a new one before that.
const RENEW = 13 * 60 * 1000;
let proof = "";
let proofStart = 0;
let renewal = null;
/** The key during a sign-out that the server did not confirm yet. */
let leaving = null;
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
async function send(path, body, signal) {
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
      signal,
    });
  } catch (error) {
    // The page stopped this request, for example because a newer one replaces it.
    if (signal?.aborted) throw error;
    throw lose(isWrite);
  }
  // This address belongs to an earlier start of the program.
  if (answer.status === 421) throw lose(isWrite);
  if (!answer.ok) {
    throw new Failure(answer.status, await answer.json().catch(() => null));
  }
  return answer;
}

async function read(path, body, signal, kind = "json") {
  return (await send(path, body, signal))[kind]();
}

/** Sends a request of a person who is signed in. Returns the answer: "json", "text" or "blob". */
export async function call(path, body = {}, signal, kind) {
  if (performance.now() - proofStart > RENEW) await resume();
  try {
    return await read(path, body, signal, kind);
  } catch (error) {
    // After a sleep of the computer, the proof can be too old. The server did nothing yet, so the
    // request can go out again, also a write.
    if (!(error instanceof Failure) || error.status !== 401) throw error;
    if (await resume()) return read(path, body, signal, kind);
    if (!leaving) dispatchEvent(new CustomEvent("lobster-signed-out", { detail: error }));
    throw error;
  }
}

/** Gets a new proof for the session. Returns false when the person must sign in. */
export function resume() {
  renewal ??= renew().finally(() => (renewal = null));
  return renewal;
}

async function renew() {
  try {
    const { challenge } = await read("/api/challenge", {});
    const key = leaving ?? (await stored((keys) => keys.get("browser"), "readonly"));
    if (!key) return false;
    const text = new TextEncoder().encode(`${PURPOSE}\n${location.origin}\n${challenge}`);
    const signature = await crypto.subtle.sign({ name: "ECDSA", hash: "SHA-256" }, key, text);
    ({ proof } = await read("/api/resume", { challenge, signature: hex(signature) }));
    proofStart = performance.now();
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
  const pair = await crypto.subtle.generateKey(ALGORITHM, false, ["sign"]);
  await stored((keys) => keys.put(pair.privateKey, "browser"), "readwrite");
  const browser = hex(await crypto.subtle.exportKey("raw", pair.publicKey));
  const answer = await read("/api/sign-in", { name, password, browser });
  proof = answer.proof;
  proofStart = performance.now();
  return answer.name;
}

/**
 * Ends the session on the server. Without its confirmation, this throws, and the page can call it
 * again: the key leaves the storage at once, and stays in the memory of this page until then.
 */
export async function signOut() {
  leaving ??= (await stored((keys) => keys.get("browser"), "readonly").catch(() => null)) ?? null;
  await removeKey();
  try {
    await call("/api/sign-out");
  } catch (error) {
    // The server does not know this session any more, so it is over.
    if (!(error instanceof Failure) || error.status !== 401) throw error;
  }
  proof = "";
  leaving = null;
}

/** Removes the key and the proof of this browser. */
export async function forget() {
  proof = "";
  leaving = null;
  await removeKey();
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
