# Security rules

The [threat model](threat-model.md) gives the reasons. Each rule has an ID that never changes and is never used
again. A change that breaks a rule needs the approval of the owner.

**MUST** and **MUST NOT** have no exceptions in a release. The column "State" is about the commit `74d095e` of
the branch `m2-links`:

- **now**: the code does it, and a test or a reading of the code shows it.
- **not met yet**: the rule is required, and the part that exists does not follow all of it.
- **new**: the part does not exist on this branch. It must follow the rule from its first release.

"Attack test" means a test that sends the bad request to a real server or client on `127.0.0.1`. When a test
fails because a rule is not met, fix the program, and do not change or skip the test. Send the details of a
weakness that is not fixed as [SECURITY.md](../../SECURITY.md#report-a-problem) says, and not in this page.

## Server and engine

| ID | Rule | Check | State |
| --- | --- | --- | --- |
| SRV-01 | The server MUST listen on `127.0.0.1` by default. Another address MUST need TLS or a flag that names the danger | Start it with each kind of address | now |
| SRV-02 | Each request MUST need a valid token, except `/healthz` and `/readyz`, which MUST tell nothing but `ok` or busy | Attack test: each route with no, a wrong, an old and a removed token | now |
| SRV-03 | There MUST NOT be a setting that turns tokens off, and no token that exists by default | Read the arguments; start without tokens | now |
| SRV-04 | A token MUST have at least 256 bits from the random source of the system. The disk MUST have only its hash, in a file with the mode `0600` | Test of the file and its mode | now |
| SRV-05 | The time of an answer MUST NOT help a client to find a secret. A random token with 256 bits can be looked up by its SHA-256, because nobody can choose the start of that hash. A comparison with a password hash, a MAC or a secret of another kind MUST take constant time | Reading: the server looks for the hash of a token | now |
| SRV-06 | A token MUST have an end by default. The server MUST refuse an old or removed token from the next request on, also on an open connection | Attack test on one connection | now |
| SRV-07 | The server MUST accept a token only in `Authorization`, and never in an address or a cookie | Attack test | now |
| SRV-08 | Tokens, queries, values, file names of records and the text of a request MUST NOT be in the log or in the metrics | Attack test with a marker in each place; look for it in the log | now |
| SRV-09 | An error MUST NOT have a path, a page or another internal text. It MUST NOT tell a client with a role about a record or a collection that the role hides, except for the list in `SECURITY.md` | Attack test with two users | now |
| SRV-10 | The engine MUST apply the role on each path: query, total, link, `has()`, file, dry run, describe, history, backup, metrics, MCP and error. A new path MUST have a test with two users before it is merged | Attack test with two users on each path | now |
| SRV-11 | Each change that can widen what a role shows MUST need the role `admin` | Attack test with a `write` token for each operation on the schema | now |
| SRV-12 | A query MUST take values as bound parameters, apart from its text. A parameter MUST NOT become a name, an operator or a stage | Attack test | now |
| SRV-13 | The server MUST refuse each request with an `Origin`, and MUST NOT send a header that permits another origin | Attack test, also with `Origin: null` and a preflight | now |
| SRV-14 | The server MUST refuse each request with data whose `Host` is not one of these: a loopback address, such as `127.0.0.1` or `[::1]`, with any port or none; the address that the connection used; `localhost` with the exact port, only when the server listens on loopback; a name that the owner gave with `--host`; and a whole name or address in its certificate. A name that fits only a `*` of the certificate is not one of them. A missing `Host`, two of them, and an absolute address with another name MUST be an error | Attack test | now |
| SRV-15 | Head, body, answer, rows, nesting, memory, time and connections MUST have limits. A client without a token MUST NOT reserve memory for a body | Attack test: large, slow, cut and wrong requests | now |
| SRV-16 | One token MUST NOT be able to take all places for queries, bodies or files. The documented limit: with less than 512 MiB of `--memory`, there is one place for queries and one for files, so one client can delay the others. Several tokens together can delay requests of others by up to 10 seconds, but not those of an `admin` token | Attack test: slow uploads with one token, and a query with another | now |
| SRV-17 | Many failed tokens from one address MUST become slower or get 429, and MUST NOT fill the log | Attack test | now |
| SRV-18 | TLS MUST be 1.2 or later, with a maintained library. The private key MUST NOT be in a log or an error, and the server MUST warn when other users can read its file | Test of the warning; reading of the versions of TLS | now |
| SRV-19 | Data, tokens, keys, backups and exports MUST have the mode `0600` from the moment they exist. A client MUST NOT choose a path on the disk of the server | Test of the modes; attack test with `../` in each name | now |
| SRV-20 | A stored file MUST go out as a download: `application/octet-stream`, `nosniff`, a policy that permits nothing, and an encoded name | Attack test with HTML, SVG and a name with quotes and line ends | now |
| SRV-21 | An import MUST limit the size, the unpacked size, the cells and the text while it reads. It MUST NOT open a link, a macro or an external XML entity | Fuzz targets `import` and `excel`; test files | now |
| SRV-22 | Text from a database MUST NOT control a terminal. All control characters MUST be removed or escaped, also `U+007F` to `U+009F`, and those that change the direction of the text | Test of each command that prints data | now |
| SRV-23 | The server MUST NOT open a connection to an address that comes from a client or a record | Reading: it opens none now. A webhook needs its own rules first | now |
| SRV-24 | A client on the same computer MUST be able to check that it talks to the real server before it sends a token. [The two ways](#how-a-client-checks-the-server) are a Unix socket and a pinned certificate. `lobster web` MUST use one of them | Attack test | not met yet |
| SRV-25 | An address MUST NOT need a value of a record, such as the name of a file: a proxy writes addresses to its log | Reading of the routes | now |
| SRV-26 | A key that makes a second try of a write safe MUST be saved in the same transaction as the write and stay after a restart. It belongs to the identity of the token and to a hash of the whole request: another request with it is refused, and another token MUST NOT learn that it exists. Two at the same time run once. Before the saved answer goes out, the server MUST check the token and what it permits now. The lifetime is stated, the space for each token has a limit, and a key MUST NOT go away early. A key has at least 128 random bits | Attack test | not met yet |
| SRV-27 | A listener on loopback, of `lobster serve` and of `lobster web`, MUST hold `127.0.0.1` and `::1` with the same port, for itself only. When one of them is taken, it MUST NOT start. When the computer gets IPv6 later, it MUST take `::1` too or stop | Tests of the listeners on macOS, and reading. Windows is not tested | now |

### How a client checks the server

SRV-24 has two ways. Each one stops before the client sends a byte of a request:

- **A Unix socket, on macOS and Linux.** Its folder has the mode `0700` and the socket `0600`. After the client
  connects, it asks the system for the user of the other side and compares it with the expected one. A different user,
  or no answer from the system, is an error. The client MUST NOT try TCP then.
- **A pinned certificate, on Windows and for a server on another computer.** The connection uses TLS 1.3. The client
  compares the certificate with the pinned one and also checks the signature of the handshake, because everybody can
  copy a certificate. It MUST NOT trust a certificate because it is the first one. Only its owner can write the file
  with the pin.

TCP to `127.0.0.1` without TLS does not follow SRV-24. An SDK or an MCP client with an address can use it when the
person chooses it, and its documents MUST say that another program can take the port and get the token. It MUST NOT
be used between `lobster web` and `lobster serve`.

## Web app

The web app is a process of its own, `lobster web`. It has the tokens, and the browser never gets one.

| ID | Rule | Check | State |
| --- | --- | --- | --- |
| WEB-01 | It MUST listen on `127.0.0.1` by default. Another address MUST need TLS, or a flag for a proxy that adds TLS | As SRV-01 | new |
| WEB-02 | Each route with data MUST need a session. The list of open routes MUST be short, and a test MUST compare it with all routes | Attack test on each route without a session | new |
| WEB-03 | Passwords MUST be stored with Argon2id and a salt for each. The number of hashes at the same time MUST have a limit | Read the stored data; many sign-ins at the same time | new |
| WEB-04 | An unknown user and a wrong password MUST give the same answer after the same work | Attack test: compare the answers and the median times | new |
| WEB-05 | Failed sign-ins MUST have a limit for the user and for the address. The limit MUST NOT let a stranger lock a user out for long | Attack test | new |
| WEB-06 | The first user MUST NOT have a default password. Nobody on the network MUST be able to create the first user before the owner does | Start with an empty state, and try it | new |
| WEB-07 | The id of a session MUST have at least 128 random bits, be new after each sign-in, and be stored only as a hash. A session MUST end after a time without use and after a total time | Attack test with an id from before the sign-in, and with an old one | new |
| WEB-08 | The cookie MUST be `HttpOnly`, `SameSite=Strict` and `Path=/`. Over TLS it MUST also be `Secure` and have the prefix `__Host-`. On loopback without TLS, its name MUST have the port, because cookies do not separate ports | Read the header in both modes | new |
| WEB-09 | A sign-out, a new password, a removed user and a removed token MUST end the sessions that they concern, on the server and at the next request | Attack test with the old cookie | new |
| WEB-10 | Each request that changes something, also sign-in and sign-out, MUST have an `Origin` equal to the scheme, name and port of the app. A missing one or `null` MUST get 403. `GET` MUST change nothing | Attack test on each such route | new |
| WEB-11 | Each request MUST have a `Host`, with its port, from a fixed list. This stops a name that changes to `127.0.0.1` | Attack test, also on open routes | new |
| WEB-12 | Routes with data MUST refuse `Sec-Fetch-Site: cross-site` and `same-site`. A missing header MUST NOT replace WEB-10 | Attack test | new |
| WEB-13 | It MUST NOT send `Access-Control-Allow-Origin` | Attack test with a preflight | new |
| WEB-14 | The policy for content MUST start with `default-src 'none'` and MUST NOT have `unsafe-inline`, `unsafe-eval`, `*` or another host. It MUST have `frame-ancestors 'none'`, `base-uri 'none'`, `form-action 'self'` and `object-src 'none'`. If the 3D views need WebAssembly, only `wasm-unsafe-eval` is permitted | Read the header on each page and error | new |
| WEB-15 | Text from the database MUST go into a page as text. `innerHTML`, `document.write`, `eval` and similar functions MUST NOT get data. A link from data MUST have the scheme `https`, `http` or `mailto` | A lint, and a test with script text in each name, value, file name and error | new |
| WEB-16 | All answers MUST have `nosniff`, `Referrer-Policy: no-referrer`, `Cross-Origin-Opener-Policy: same-origin` and `Cross-Origin-Resource-Policy: same-origin`. Those with data MUST also have `Cache-Control: no-store` | Attack test on each route | new |
| WEB-17 | Each user MUST have a token of the server with the smallest role. The web app MUST NOT use an `admin` token for the request of another user, and MUST NOT decide itself which records a user sees | Attack test with two users on query, search, link, total, file, export and error | new |
| WEB-18 | Tokens MUST be encrypted on the disk, MUST NOT go to the browser, and MUST be removed from the memory at the end of the session | Look for the token in all answers and files | new |
| WEB-19 | It MUST send tokens only to the one server from its start options, follow no redirect, and check who the server is (SRV-24). No address MUST come from a request | Attack test: a false server and a redirect | new |
| WEB-20 | Scripts, styles and fonts MUST come from the app itself. It MUST NOT load from another host, and MUST NOT send usage data | Record all requests of a page | new |
| WEB-21 | An upload MUST have the limits of SRV-15 and SRV-21, enforced while it arrives and while it is unpacked. Its temporary file MUST have the mode `0600`, a random name, and go away also after an error | Attack test: too large, cut, and a small file that unpacks to a large one | new |
| WEB-22 | A stored file MUST be a download, as SRV-20. The app MUST NOT show HTML, SVG or PDF from the database in its own origin | Attack test with HTML and SVG | new |
| WEB-23 | A deletion for ever, a new role, a new token and an export of all data MUST need a clear question, and the last three a recent sign-in | Test in a browser, and an attack test without the sign-in | new |
| WEB-24 | Data, tokens and the values of a session MUST NOT be in any storage of the browser, an address or the console. This includes `localStorage`, `sessionStorage`, IndexedDB and the cache. The only exception is a key for signatures in IndexedDB that a script cannot export | Look at all of them after a test in a browser; try to export the key | new |
| WEB-25 | Its log and errors MUST follow SRV-08 and SRV-09, and MUST NOT have a password, a cookie or the id of a session | Attack test with markers | new |
| WEB-26 | The cookie alone MUST NOT return data or change anything. Each route with data MUST also need a request key. The app gives one only for a signature of a challenge, with the key of WEB-24. A challenge MUST work one time and for a short time | Attack test on each route with only the cookie; use a challenge two times, late, and in another session | new |
| WEB-27 | It MUST NOT have a service worker, and MUST refuse each request with the header `Service-Worker`. It MUST clear the storage of its origin at a sign-out and before a sign-in | Attack test; put a worker and a value there, sign in, and look for them in each supported browser | new |

## SDKs

| ID | Rule | Check | State |
| --- | --- | --- | --- |
| SDK-01 | An SDK MUST refuse `http` to an address that is not loopback, before it sends a byte. There MUST NOT be an option for it | Attack test in each language | new |
| SDK-02 | "Loopback" MUST be the address of the connection, `127.0.0.0/8` or `::1`, and not a name that somebody can point elsewhere | Test with a name that gives another address | new |
| SDK-03 | It MUST check the certificate and the name of the host. It MUST NOT have an option that turns this off. A private authority MUST be added as a certificate | Attack test: own, old and wrong-name certificate; search for such options | new |
| SDK-04 | It MUST NOT follow a redirect. A redirect is an error | Attack test: a second server must get no request | new |
| SDK-05 | It MUST ignore proxies from the environment for loopback. For other hosts, the token MUST go only through TLS from end to end | Test with `HTTP_PROXY`, `HTTPS_PROXY` and `ALL_PROXY` | new |
| SDK-06 | The token MUST NOT be in the text, debug, JSON, pickle or inspect output of any object, or in an exception, its causes, a warning or a log | Test with a marker token on each object and error | new |
| SDK-07 | The text of an error MUST have only the status, a code and the operation. The text of the server can have data, so it MUST be behind an accessor whose document says so | Test with a marker value | new |
| SDK-08 | The token MUST go only into `Authorization`. An address with a user, a password, a query or a fragment MUST be an error, and that error MUST NOT show the address | Test of the addresses | new |
| SDK-09 | A token MUST have only the characters of a token. Line ends and other control characters MUST be an error, without the token in its text | Test with line ends | new |
| SDK-10 | Values MUST go as bound parameters. An SDK MUST NOT offer a function that escapes or joins query text, and MUST NOT have a public release before SRV-12 is done | Search the public functions; attack test through each SDK | new |
| SDK-11 | Each part of an address MUST be percent-encoded. A control character in a name MUST be an error | Test with `/`, `..`, `&`, `#`, `%` and line ends | new |
| SDK-12 | Connecting, reading and the whole request MUST have a time limit by default. The size of an answer MUST have a limit, also after unpacking | Attack test: a server that is slow, endless or too large | new |
| SDK-13 | It MUST NOT send a write again by itself, whatever the status is, before SRV-26 is done. After that, only with the same key, only when the server says that it supports keys, and well before the key ends. In all other cases, the result of the write is unknown. A `503` says that nothing was saved only when it has `Lobster-Api-Version` and an error code: a `408`, `502`, `503` or `504` of a proxy says nothing. A read can go again after `503` or `429`, a small fixed number of times, with a limit for `Retry-After`, and never after the deadline of the caller | Attack test: the server closes before the answer, and a proxy answers `503` | new |
| SDK-14 | It MUST read answers only with a JSON parser that makes plain data, and never makes an object of a class that the answer names | Reading; test with `__proto__` in JavaScript | new |
| SDK-15 | A download MUST go to a path that the caller gives. The name from the server MUST NOT become a path by itself, and an existing file MUST NOT be replaced by default | Test with `../` in the name | new |
| SDK-16 | The JavaScript SDK MUST refuse to start in a browser, because a token there is open to each script of the page | Test with a browser environment | new |
| SDK-17 | Examples MUST read the token from the environment or a secret store, and never have one in the code | Search the examples | new |
| SDK-18 | It MUST NOT send data to a host other than the server, and MUST NOT look for a new version | Record all connections | new |
| SDK-19 | For `http`, the name `localhost` MUST mean `127.0.0.1` only. An SDK MUST NOT try another address for it | Attack test: only a server on `127.0.0.1` gets a request | new |

## MCP server

| ID | Rule | Check | State |
| --- | --- | --- | --- |
| MCP-01 | It MUST only read by default. A write MUST need `--allow-writes`, or a token with that right | Attack test: call each tool without the right | now |
| MCP-02 | It MUST check the right on each call, also when the tool is not in the list | Attack test: call a tool that is not in the list | now |
| MCP-03 | A call MUST have the role of its token on each tool | Attack test with two users | now |
| MCP-04 | Without a token of the owner, a tool MUST NOT save roles, triggers or scheduled actions, make a token or a backup, or remove history | Attack test with a `write` token | now |
| MCP-05 | A tool MUST NOT take a path on the disk, an address or a command | Read the schemas in a test | now |
| MCP-06 | The instructions, the tools that return data and the documents MUST say that values are data. Names, rules and texts of the schema are data too | Test of the texts | not met yet |
| MCP-07 | Text from a record MUST be only in a tool result. It MUST NOT be in the instructions or in the description of a tool | Test with a marker | now |
| MCP-08 | An answer MUST have limits for rows, bytes, memory and time | Attack test | now |
| MCP-09 | A tool that writes MUST have the mark `destructive`, and a dry run. The history MUST have the name of the token | Read the list of tools; look at the history | now |
| MCP-10 | Over HTTP it MUST follow all rules of the server. Over standard input it MUST NOT open a port | Attack test on `/mcp`; list the open ports | now |
| MCP-11 | A tool that shows documents MUST read them from the program. It MUST take the name of a page from a fixed list | Attack test with `../` and an address | new |
| MCP-12 | An error MUST follow SRV-08 and SRV-09. The output for the protocol MUST NOT have log lines | Attack test with markers | now |
| MCP-13 | The documents MUST show a token with the role `read`, or a role of the database, as the first example for an agent | Reading | not met yet |
| MCP-14 | A setup example MUST NOT put the address of a server into a file that a project shares, next to a variable or a helper that gives the token. A person who edits the file can send the token to another address. The example MUST use the configuration of the user | Search the documents for shared files with an address | new |

## Documents and landing page

| ID | Rule | Check | State |
| --- | --- | --- | --- |
| DOC-01 | An example MUST be safe when a person copies it: loopback or TLS, the smallest role, a token with an end, and values as parameters | Reading; the test of the examples | not met yet |
| DOC-02 | A document MUST NOT have a real token, key, address or name. Data MUST be from the demo | Search for `lob_` and for private keys | now |
| DOC-03 | A page MUST NOT say that nobody can break something, or that an experimental part is ready. It MUST link to what LobsterDB does not protect | Reading | now |
| DOC-04 | The landing page MUST be static, load nothing from another host, set no cookie, and send no usage data | Record all requests | new |
| DOC-05 | It MUST have a policy for content as WEB-14. When the host cannot send headers, a `meta` element MUST have it, and the page MUST NOT have a form | Read the page and the headers | new |
| DOC-06 | An example MUST NOT pipe a download into a shell. A download MUST have a checksum and a signature, and the page MUST show how to check them | Reading | new |
| DOC-07 | An example MUST NOT put a token in an address or in an argument that other users of the computer can see | Search the documents | not met yet |
| DOC-08 | Each document that shows `--without-tls` MUST say in the same place what must be in front of it | Reading | now |
| DOC-09 | The documents of the web app MUST say that another program can take its port while it is stopped, show a false page for the sign-in, and use what the browser stores for that address | Reading | new |
| DOC-10 | An example for a client on the same computer MUST use the literal address of the server, `127.0.0.1` or `[::1]`, and not a name | Search the documents | new |

## Build and publishing

| ID | Rule | Check | State |
| --- | --- | --- | --- |
| BLD-01 | A new library MUST have the approval of the owner, with its name, version, license and reason. An SDK MUST use the standard library of its language where that is sufficient | Review of the lock files | now |
| BLD-02 | A lock file MUST pin all versions, and a build MUST fail when it does not fit | `--locked`, `npm ci` and the same for the others | now |
| BLD-03 | A known vulnerability MUST stop the checks. An exception MUST have a reason and an end date | `cargo deny check`; the same for each language with libraries | now |
| BLD-04 | Install scripts of packages MUST be off. A package of ours MUST NOT have one | Read the settings and the package | new |
| BLD-05 | Actions, images and tools of a build for a release MUST have the hash of their content. For other builds, an exact version is sufficient. A job MUST have only the right to read, unless it needs more | Reading of `.github` and `Dockerfile` | now |
| BLD-06 | A package MUST have only a fixed list of files. A test MUST look for tokens, keys, databases and paths of a home folder in it | Test of the package | not met yet |
| BLD-07 | Only the owner publishes. A job MUST use a short-lived identity of the registry and not a stored token | Reading | new |
| BLD-08 | A release MUST have checksums and a signature | `scripts/release.sh verify` | now |
| BLD-09 | A test that runs examples of a document MUST run only those that a person marked one by one. All others stay unrun. A cloud tool, an installation, a package manager, `sudo`, a service and a deletion MUST NOT be in a marked example | Attack test: an example without a mark, and a marked one with each of these | new |
| BLD-10 | The runner MUST start programs itself, by name, from a short fixed list. It MUST refuse everything else, also through a shell, `env`, `xargs`, `eval`, a substitution, a script, a path or an alias. To give a text to a shell after a search for bad words does not follow this rule | Attack test: each of these ways, with a stand-in | new |
| BLD-11 | The `PATH` of the runner MUST have only the permitted programs, and `HOME` MUST be a new empty directory. The environment MUST start empty, so it has no variable of a cloud, a token, a proxy, an agent for keys or a configuration file. A new `HOME` alone is not sufficient: a sign-in can also come from a variable, the keychain, a configuration in another place, a socket of an agent or the metadata address of a cloud. All of this is also for each program that a test starts, and not only for examples: it gets the variables that the test names, and no others | Attack test: a stand-in writes its environment; set markers for each of these before the start | new |
| BLD-12 | An example MUST reach only loopback, and the system MUST enforce this where it can. Where it cannot, the runner says so. A time limit MUST stop the complete group of processes | Attack test: a connection to another address, and a child that stays after its parent | new |
| BLD-13 | A command that a protection refused MUST NOT run again in another form, in parts or from a file. Stop, report it, and ask the owner | Reading of the history | new |
| BLD-14 | The tests of a runner MUST use harmless stand-ins that write down each call, and MUST NOT call a real cloud tool, not even for its version | Attack test: no stand-in has a call | new |

## Order of work

Before a public SDK: SRV-12 and SRV-25. Before the web app opens to other computers: SRV-14, SRV-16,
SRV-17 and SRV-24, and all WEB rules. Before any test runs an example of a document: BLD-09 to BLD-14.
