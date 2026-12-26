# The security design of the web app

This page is for a review. `lobster web` uses only standard algorithms, from `aws-lc-rs` and from WebCrypto in the browser. It
follows published designs. This page names them, and gives each difference with its reason.

## The accounts file

The design is password-based encryption as PBES2 in RFC 8018, with the authenticated encryption of RFC 5116.

| Part | Choice | Source |
| --- | --- | --- |
| Key from the password | Argon2id, 64 MiB, 3 passes, 1 lane, a random salt of 128 bits | RFC 9106. Its second recommended option has the same memory and passes, with 4 lanes |
| Encryption of the token | AES-256-GCM, a random nonce of 96 bits | NIST SP 800-38D |
| Bound to the data | A fixed text, the format, the name and the version of the account | Associated data of RFC 5116 |
| Random numbers | `SystemRandom` of `aws-lc-rs` | |

Differences:

- **AES-GCM in place of AES-CBC**, which PBES2 names. GCM also finds changes in the file.
- **No separate hash of the password.** A successful decryption is the check. So there is only one value to attack, and the web
  server cannot get a token without the password.
- **Argon2id in place of PBKDF2**, which PBES2 names. It needs memory for each try, so special hardware helps an attacker
  less. The crate `argon2` computes it, because `aws-lc-rs` does not have it.
- **1 lane in place of 4.** The crate would compute 4 lanes one after another here, so they would help only an attacker.

Each account stores its algorithm, memory, passes and lanes. The program refuses an account that asks for more than
128 MiB, 10 passes or 4 lanes, so a changed file cannot use up the memory.

Measured with a debug build on a Mac with other work running, where `argon2` itself was optimized:

| Sign-ins at the same time | Median time | Slowest | Memory of `lobster web` |
| --- | --- | --- | --- |
| 1 | 0.11 s | 0.12 s | 79 MiB |
| 8 from new browsers | 0.32 s | 0.43 s | 144 MiB |
| 8 from known and 8 from new browsers | 0.33 s | 0.45 s | 273 MiB |

At most 4 checks run at one time, so the memory does not grow with more sign-ins. The system does not take it back
at once after the last check.

Each password makes a new salt and thus a new key, so a key encrypts only one value. A nonce cannot repeat under it.

## A new password

It also replaces the token of the server:

1. `DB.tokens` gets a second token with the same name, role and last day.
2. `DB.web-accounts` changes in one step (a new file, `fsync`, rename). It has the new token under the new password.
3. The old token goes away.

After a stop before 2, the old password works. After a stop between 2 and 3, the new password works. In both cases there is one token
too much, and the next sign-in of this person removes it. A lock of the operating system on `DB.web-accounts.lock` holds
during 1 and 2. The system gives it back when the program ends, so a crash blocks no later change.

## The session

The session is a random cookie as in the OWASP Session Management Cheat Sheet. The second secret follows the idea of DPoP
(RFC 9449): a request must come from the browser that signed in, and a copied cookie is not sufficient.

1. At the sign-in, the browser makes a key pair for ECDSA P-256 with SHA-256. No script can export the private key. The public
   key goes with the password.
2. The answer has the cookie (`HttpOnly`, `SameSite=Strict`) and a *proof* of 256 random bits. The page keeps the proof in
   its memory and sends it in the header `X-Lobster-Proof`. The server stores only the SHA-256 of both.
3. After a reload, the memory is empty. The page gets a challenge of 256 random bits, signs it, and gets a new proof.

All tabs share one place for the key, so each page also keeps the key of its session in memory. It renews the session
with this key, and stores it again after each yes of the server. The key leaves the memory with the session. A page that
starts without a session removes no key, because another tab can be in the middle of a sign-in.

The signed text is `lobster web: continue a session`, the origin, and the challenge, each on its own line. A challenge works one
time, for 30 seconds, in one session.

**A request names the session that its page belongs to.** All tabs of a browser send the same cookie, so another person can
sign in at one tab while a second one still has the data of the last person. The answers of `/api/sign-in`, `/api/challenge`
and `/api/resume` have the value `session`: the SHA-256 of `lobster web session id v1`, a zero byte and the stored SHA-256
of the cookie. It is not a secret and gives no access. The page sends it back in the header `X-Lobster-Session`.

- The server answers 401 to a request for data, a write or a sign-out without this header, or with the value of another
  session, also when the cookie and the proof are good. The session of the cookie goes on.
- `/api/resume` gives no new proof to a page that names another session. A page that starts has no data and names none.
- `/api/challenge` answers with the value of the cookie. When this is another one, the page removes its data at once and
  starts again. It does not repeat its last request.
- When somebody signs in while a page still asks for the last session, the page drops these answers and goes on with the
  new session. After a sign-out in another tab, it asks for a sign-in.
- When another tab reports a sign-in or an end while a page signs in, the page asks `/api/challenge` before it stores its key
  and shows data. When the cookie has another session by then, the page goes on with that one. Without a yes, the sign-in fails
  and the page stores nothing.

| DPoP, RFC 9449 | Here | Reason |
| --- | --- | --- |
| The browser signs each request | It signs once for each load of the page and at least every 15 minutes, and then sends the proof | A script in the page could use the key in both designs. The proof is never in the storage. It can be stolen only from the memory of the page, or from the connection, which stays on this computer or has TLS |
| The proof is a JWT with `typ`, `alg` and `jwk` | A fixed text without a choice of the algorithm | There is one algorithm, so no parser and no attack on `alg`. The key comes from the session and never from the request |
| `htm` and `htu` name the method and the address | The origin only | The signature is good for one route, `/api/resume` |
| `iat` and `jti` against a second use | A challenge from the server, one time and 30 s | It does the work of the `nonce` of section 8, and needs no equal clocks |
| `ath` binds an access token | The challenge exists only in the session of the cookie | There is no access token in the browser |

**This is weaker than DPoP if the proof itself leaks.** Somebody with the cookie and the proof can then send requests until the
proof ends. With DPoP, a stolen signature works for one request only. These limits make the time short:

- Each load of the page gets its own proof, and it works only with the cookie of its session.
- A proof ends 15 minutes after its start. A use does not make it longer. The page gets a new one after 13 minutes, with a new
  challenge, before its next request.
- A new proof does not count as a use of the session, so a page that nobody touches still loses its session after 30 minutes.
- The proof is only in the header of requests to the address of the page. It is never in an address or in the storage.

## The clocks

Two clocks measure the time of a session, a proof, a challenge and the password before an export. The time is over when one
of them says so, and also when a clock goes back or cannot be read.

| Clock | macOS | Linux | Other systems |
| --- | --- | --- | --- |
| Steady | `CLOCK_MONOTONIC`, which counts during sleep | `CLOCK_BOOTTIME`, which counts during sleep | The monotonic clock of Rust, which can stand still during sleep |
| Time of day | Yes | Yes | Yes |

The wait after wrong passwords uses only the steady clock, because a person can set the time of day. If the program cannot
read the steady clock, the wait has its longest time.

The page compares `performance.now()` and `Date.now()` in the same way. It counts from the time when it sent a request, so a late
answer does not make a session look new.

## A page that nobody touches

The page asks `/api/challenge` if its session is still good. The server then looks at the session, the account, the role and the
token, and gives the same answer for each reason. The question does not count as a use of the session.

- The page covers its data when it goes out of sight, before the browser stops it. The cover is a modal window, and
  `visibility: hidden` removes all the rest from the picture, the keyboard, the search and screen readers.
- Only a yes removes the cover: a status 200 with a complete challenge and the value of the session of this page, within 5
  seconds. An error or no answer is not a yes. Another answer with status 200 is from another program, and the data goes at
  once. Answers to other requests confirm nothing, so the page asks each minute also while somebody works.
- The cover goes only from a page that the browser calls visible, or within 5 seconds after a real key or mouse button. The
  focus is not sufficient, because a hidden page can have it. When the browser calls the page hidden and the last real key or
  button is more than a minute old, by either clock, the cover comes back, also when the server confirms the session.
- At each end, the style sheet hides the data first. Then the data leaves the page, and only then does the code of a screen
  run. When a later step fails, nobody can read the data.
- An error is also not a no, because a short failure of the database server must not destroy an edit. The page asks
  again every 5 seconds. When the last yes is more than 5 minutes old, the next failed question removes the data. After a
  sleep, the page thus asks one time before it removes an edit.
- When 30 minutes without a use or 12 hours are over, the data leaves the page without a question. `/api/me` gives the age
  of the session, so a page that loaded again also knows the 12 hours.
- The message at an end has fixed texts and numbers, and no name of a record, a chart or a file. It counts the edits that
  never went out, or that the server refused, as not saved. It counts the changes without a clear answer separately, because
  the answer does not reach the page any more, and it tells about an import that stopped after its first step.
- When the file of an export has arrived, the page asks one more time, and gives the file to the browser only after a yes to
  this question and without a cover. Until then, the file has no address. It waits for at most 5 minutes, also when the server
  says yes in this time. When the data leaves the page first, the file goes too, and the message counts it as not exported.

After the end by time, the page keeps the place of the person for the next sign-in: only the name of the screen and the
collection. The text of a filter or query is gone. No page shows the place. It is for one account, and not for one name. `/api/me` gives
the SHA-256 of `lobster web account id v1`, a zero byte and the version of the account. The version is random, it is not the
salt, and it is new for each account and each password. The page deletes the place after 12 hours.

## The end of a session

1. The page removes the key from the storage of the browser, and keeps it only in its memory.
2. It asks the server to end the session. The server removes the session with its token, and the browser its cookie.
3. After the answer, the page forgets the key and the proof.

If step 2 fails, the page says "You are not signed out yet". With the key in its memory it can get a new proof, so a new try
also works after 15 minutes. The answer 401 means that the session was over before.

A request can have two cookies with the name of the session. Then nobody knows which one is from the server. The answer
removes the name for each path and domain that this address can have. If the proof belongs to one of the sessions, the
server ends it, because its browser cannot use it any more. The answer has the code `cookies_changed`.

## When the server is gone

After the first request without an answer, or with 421, the page sends nothing more, because another program can have the port. It
says that LobsterDB stopped, counts the edits that are not saved, and never asks for a password. The data leaves the page when
the person leaves the tab or the time of the session is over. It leaves at once when another program answers, or when the
connection breaks after more than one second. A browser does not tell a page why a connection failed, so the page takes a
failure within one second as a port without a program.

Requests can still go to another program that took the port. They have the cookie and the proof of a session that ended with
`lobster web`, and their content, for example what a person types:

- When the program gives no answer, 421 or a redirect, it gets one request.
- When it answers 200 to all requests, it gets them until the next check of the session, which is up to about 70 seconds.
- **The check stops a program that is there by accident, and not one that imitates LobsterDB.** Such a program can answer
  the check too. Only TLS shows a browser which program answers.

## The database server

- A Unix socket: the system tells which user runs the other side, before the first byte.
- TLS 1.3 with one exact certificate. This is the pinning of RFC 7858, section 4.2, with the complete certificate in
  place of the hash of its key. `rustls` checks the signature of the handshake. There is no trust on first use.

Each request has a new random value in `Lobster-Request-Check`, and the server repeats it in its answer. When the value is
missing or different, `lobster web` closes the connection and does not use the answer. So a connection with one answer too many
cannot show a person the data of another one. A read on a connection that was open before goes out one more time on a new
connection. A write never does, and its result is then unknown.

## Files

A process of its own reads each uploaded file and writes each exported one. `lobster web` starts its own program for this, with
an empty environment, and sets the limits before the program reads a byte. The parent does not trust the result: it accepts
only changes to the collections of the recipe, and only to insert and update records, and to make a collection or an index.

The browser sends the file again with each step. So no upload waits on the disk between two steps, and nobody must remove it
later. The names of the files are in no path, no log and no process list.

## A known browser

After a sign-in, a browser gets a cookie with HMAC-SHA-256 over the name and a random number. It only selects the queue and the counter
for wrong passwords, as in the OWASP page "Slow Down Online Guessing Attacks with Device Cookies". It gives no access.
