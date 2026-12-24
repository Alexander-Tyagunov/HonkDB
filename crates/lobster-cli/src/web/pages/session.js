// The session of the page. The proof is only in this module, and never in the storage of the browser.
// The browser stores one private key for this address, and no script can read it.

const PURPOSE = "lobster web: continue a session";
const ALGORITHM = { name: "ECDSA", namedCurve: "P-256" };
let proof = "";

export class Failure extends Error {
  constructor(status, answer) {
    super(answer?.error?.message ?? "The web server does not answer. Is it running?");
    this.status = status;
    this.hint = answer?.error?.hint;
  }
}

async function send(path, body) {
  let answer;
  try {
    answer = await fetch(path, {
      method: "POST",
      headers: { "Content-Type": "application/json", "X-Lobster-Proof": proof },
      body: JSON.stringify(body),
      cache: "no-store",
      redirect: "error",
    });
  } catch {
    throw new Failure(0);
  }
  if (!answer.ok) {
    throw new Failure(answer.status, await answer.json().catch(() => null));
  }
  return answer;
}

/** Sends a request of a person who is signed in, and returns the JSON of the answer. */
export async function call(path, body = {}) {
  return (await send(path, body)).json();
}

/** Continues the session after the page loads. Returns false when the person must sign in. */
export async function resume() {
  try {
    const { challenge } = await call("/api/challenge");
    const key = await stored((keys) => keys.get("browser"), "readonly");
    if (!key) return false;
    const text = new TextEncoder().encode(`${PURPOSE}\n${location.origin}\n${challenge}`);
    const signature = await crypto.subtle.sign({ name: "ECDSA", hash: "SHA-256" }, key, text);
    ({ proof } = await call("/api/resume", { challenge, signature: hex(signature) }));
    return true;
  } catch (error) {
    if (error instanceof Failure && error.status !== 401) throw error;
    return false;
  }
}

/** Makes a new key and signs in. Without a place for the key, there is no sign-in. */
export async function signIn(name, password) {
  const pair = await crypto.subtle.generateKey(ALGORITHM, false, ["sign"]);
  await stored((keys) => keys.put(pair.privateKey, "browser"), "readwrite");
  const browser = hex(await crypto.subtle.exportKey("raw", pair.publicKey));
  const answer = await call("/api/sign-in", { name, password, browser });
  proof = answer.proof;
  return answer.name;
}

export async function signOut() {
  await call("/api/sign-out").catch(() => null);
  await forget();
}

/** Removes the key and the proof of this browser. */
export async function forget() {
  proof = "";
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
