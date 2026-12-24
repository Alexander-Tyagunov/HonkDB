# Threat model of the network parts

This page covers the parts that carry data out of the file: the server, the web app, the SDKs, the MCP
server, and the documents and packages that tell people how to use them. [SECURITY.md](../../SECURITY.md)
covers the file, the queries, the imports and the limits of the engine. The [rules](rules.md) say what each
part must do and how we check it.

No software is impenetrable, and a rule helps only while its check runs.

## What we protect

| Asset | Where it is |
| --- | --- |
| Records, files and history | The database file, its backups and exports, answers of the server, the memory and the screen of a client |
| Tokens | The client that uses them. The server has only their SHA-256, in `DB.tokens` |
| Passwords, sessions and stored tokens of the web app | The web app |
| Keys | The key file of an encrypted database, the private key of the TLS certificate, the key that signs a release |
| The correct data | The database file and its history |
| The sign-ins of the owner | The cloud tools, `gh`, registries, the keychain and the agent for keys on the computer of a developer |

## Who can attack

| Attacker | Can do | Cannot do, by assumption |
| --- | --- | --- |
| A person on the network | Read and change traffic without TLS, open connections, send any bytes | Break TLS |
| A web page that a user opens | Send requests from the browser of the user, also to `127.0.0.1`, and point its own name at that address | Read the memory of the browser |
| A client with a token | Send any request, query and file that its role permits, and many of them | Use another token |
| A person who writes records | Put any text, file name and file into the database. Other people and agents read them | |
| An agent that obeys text in a record | Call each tool that its token permits, with any arguments | Use a tool that its token does not permit |
| Another program on the same computer, with another user | Connect to a port of `127.0.0.1`, or take the port before the server does | Read files with the mode `0600` |
| An author of a library or a package | Run code in a build or in a client | |
| Our own test, script or agent, by mistake | Run any command with the sign-ins of the owner, also in a cloud | |

Three are out of scope, because they can read the file or the memory of the programs: a program with the rights of
the same user, an administrator of the computer, and the owner of the database.

## Where trust changes

```
browser  --1-->  web app  --2-->  server  --4-->  engine and file
SDK, agent over HTTP  ----3---->  server
agent over standard input  ----------------5---->  engine and file
```

1. **Browser to web app.** A browser adds cookies by itself, so a cookie alone does not show that the user
   wanted the request. Needs a session, a request key, and checks of `Origin` and `Host`.
2. **Web app to server.** The web app has tokens of many users. An error here mixes users.
3. **Program to server.** The token is the only proof. Whoever has it is the client.
4. **Server to engine.** The engine applies the role to each read and write. A check only in a client or in
   the web app protects nothing.
5. **Agent to file.** `lobster mcp` has the rights of the user, so its own limits are the only ones.

## The largest risks

1. **A token gets out through a client.** A log, an error text, a crash report, an address or a redirect can
   carry it. This is the usual way in which data of a well-made server is lost.
2. **Query text made from input.** A program that puts the text of a user into a query lets that user write a
   part of the query. The answer then has all that the token can read.
3. **A browser works for the attacker.** This includes a page that sends requests, a name that changes to
   `127.0.0.1`, and a record that runs as a script in the web app.
4. **One user sees the data of another.** This includes totals, links, search, exports, errors and caches.
5. **An unsafe way to start.** Examples are a listener on all addresses, no TLS, or a token with more
   rights than it needs.
6. **An agent obeys a record.** No filter for text stops this fully. Only small rights limit the damage.
7. **A local program takes the place of the server** and collects the tokens that clients send to it.
8. **A changed library or package.** It runs with the rights of the build or of the client.
9. **Our own tests and agents use the sign-ins of the owner.** An example from a guide can make, change or
   delete things in a real account, and cost money. Nobody attacks here, so nothing looks wrong. A new `HOME`
   does not hide all sign-ins, because a session can inherit them from its environment. The rules BLD-09 to BLD-14 limit what such a test can start.

## What exists today

These statements are about the commit `74d095e` of the branch `m2-links`. The [rules](rules.md) have the state of
each requirement.

| Part | State |
| --- | --- |
| `lobster serve`: HTTP/1.1, tokens, roles, TLS, limits, values apart from the query text | Exists |
| MCP over HTTP (`/mcp`) and over standard input (`lobster mcp`) | Exists |
| Import, export and backup | Exist in the command and the app. The server only makes a backup, and stores and returns the files of records |
| Sign-in for persons, sessions, cookies, web pages | Do not exist on this branch. The server refuses each request with an `Origin` |
| SDKs, landing page, public packages | Do not exist on this branch |

## What stays a risk

- An agent can obey text in a record that it is permitted to read.
- A person who can read a record can copy it.
- A role hides records. It does not hide all signs of them: [SECURITY.md](../../SECURITY.md#roles) has the list.
- Without TLS, a browser cannot know which program answers on this computer. The documents of the web app must say
  so (DOC-09).
- A client that uses `127.0.0.1` without TLS cannot know which program answers (SRV-24).
- An attack that fills the network needs protection in front of the server.
- No person from a security company has reviewed the code.
