# Pages for the SDKs

No SDK has a release yet. This page is the outline for their documents: Java, Python, JavaScript, TypeScript, Go and
Rust. It names no class or function, because the names belong to the code. Copy them from there when they exist.

The [API contract](../api/README.md) says what an SDK must do. The rules SDK-01 to SDK-18 in `docs/security/rules.md`
say how it protects a token and the data. This page says only what the reader needs to find.

The first page is written: [Go](go.md).

## One page for each language

The folder for Go is `sdks/go`. Planned are `sdks/java`, `sdks/python` and `sdks/javascript`, also for TypeScript. The
folder for Rust is open. Each SDK has a README beside its code, with these sections in this order. A person who knows
one SDK then finds the same thing in another one.

| Section | What it answers |
| --- | --- |
| First lines | which versions of the language work, and what else the SDK needs. Say when there is no release |
| Install | the one command, with the exact name of the package. Leave it out until there is a release |
| Query | connect, ask one question with a [parameter](../lobsterquery.md#parameters), read the rows, close |
| Values | the type of the language for each [type of LobsterDB](../api/README.md#values) |
| Write | insert, update and delete in one call, which saves all of it or nothing. Then a test run that saves nothing |
| Files | upload one, and download one to a path that the program chooses |
| Errors | each kind of error, and if a write can be saved after it |
| Connection | TLS, a private certificate authority, the time limits and how many connections there are |
| Limits | the largest request, answer and file, and what the SDK repeats by itself |
| Tests | the command that runs them, and which ones need a server |

## What each page must say

- **The token.** The program reads it from a variable or a secret store and gives it to the SDK. It is not in the code,
  the address or the command. The role is `read`, except in the section about writes.
- **The address.** An example uses `http://127.0.0.1:7600`. For each other computer, it uses `https`. No option turns
  the check of the certificate off.
- **Text from a person.** It goes into a parameter and never into the text of the query. An SDK has no function that
  escapes text for a query, so the page does not show one.
- **A write without an answer.** After a broken connection, the write can be saved or not. Show how the program finds
  out before it sends the write again. The SDK does not repeat a write.
- **Exact numbers.** Say which type keeps a `decimal` and an `int` of 64 bits exact, and what happens with a normal
  number of the language.
- **Values in errors.** Say which part of an error can have data of the server, so that nobody writes it to a log.
- **Names of files.** The name comes from the person who saved the file. It is not a safe path.

## What differs between the languages

| Language | Also explain |
| --- | --- |
| Java | how to close the client and its answers, if several threads can share a client, and the exact type for decimals |
| Python | the normal and the async client, closing with `with`, and that a `float` is not exact |
| JavaScript | that it runs in Node.js and not in a browser, and that a `number` is exact only up to 2^53 - 1 |
| TypeScript | the same package as JavaScript: how to give the rows a type, and that nothing checks this type at run time |
| Go | the context that stops a call, comparing errors, and closing the client |
| Rust | the difference between the SDK for a server and the crate `lobster-core`, which opens the file itself |

JavaScript and TypeScript share one README. Its examples are JavaScript, and one section is for the types.

### Planned for JavaScript and TypeScript

Nobody has checked these four statements against the code of the SDK yet. Check each one before it goes into the README:

- One package is for both languages.
- It runs only on a server. Never put a token into code for a browser, because each visitor can read it there.
- A monitoring tool in the same process can see the header `Authorization`, and so the token.
- With Node.js 26, use 26.15.1 or later.

## Examples

- The page says which examples a test of the SDK runs. For the others, it gives the reason. The tests of these documents
  read no page about an SDK.
- All SDKs use the same small tables and the same questions, so their answers can be compared.
- An example handles its error. It does not hide it to be shorter.
- Copy the text of an error or an answer from a run.

Before a release, read the page together with the [writing guide](../writing-guide.md).
