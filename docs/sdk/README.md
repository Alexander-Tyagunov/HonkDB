# Pages for the SDKs

The languages are Java, Python, JavaScript with TypeScript, Go and Rust. Each SDK is a public package with its own version number, which is not the one of
HonkDB. A new version of HonkDB needs a new SDK only when the API has something new for it.

These documents have one short page for each language. The detailed documents, with all examples, come with each SDK, so
that they always fit its version. The short pages are [Go](go.md), [Java](java.md), [Python](python.md),
[JavaScript and TypeScript](javascript.md) and [Rust](rust.md).

## The short page here

It says only what stays true when the SDK changes:

- what the client does, and that it needs a server with version 1 of the [API](../api/README.md) that sends the header
  `Honk-Request-Check` back, as HonkDB 0.2.0 does;
- which versions of the language work;
- if there is a release, and where the detailed documents are;
- how a program keeps its token safe and uses TLS.

## What the documents of each SDK must cover

The [API contract](../api/README.md) says what an SDK must do, and the SDK rules in
`docs/security/rules.md` say how it protects a token and the data. The documents of each SDK follow this list:

1. **Sections.** All SDKs have the same ones in the same order: first lines, version of the language, install, query,
   values, write, files, errors, connection, limits, tests. A person who knows one SDK then finds the same thing in
   another one.
2. **The release.** Say when there is none. Show the command to install only when it works, with the exact name.
3. **The token.** The program reads it from a variable or a secret store and gives it to the SDK. It is not in the
   code, the address or the command. The role is `read`, except in the parts about writes and files.
4. **The address.** An example uses `http://127.0.0.1:7600`. For each other computer, it uses `https`. No option turns
   the check of the certificate off. Show how to trust a private certificate authority.
5. **Plain `http`.** Give this advice: use it only on the same computer, and start the server before the client. On a
   computer that other people use, don't leave a client running while the server is stopped.
6. **Text from a person.** It goes into a [parameter](../honkquery.md#parameters) and never into the text of the
   query. An SDK has no function that escapes text for a query, so its documents do not show one.
7. **Exact numbers.** Give the type of the language for each [type of HonkDB](../api/README.md#values). Say which
   type keeps a `decimal` and an `int` of 64 bits exact, and what happens with a normal number of the language.
8. **A write.** Insert, update and delete in one call, which saves all of it or nothing. Also show a test run, which
   saves nothing. Put a warning before an example that changes or deletes records.
9. **A write without an answer.** It can be saved or not. Show how the program finds out before it sends the write
   again. By default, the SDK does not repeat a write.
10. **Errors.** Name each kind, and say if a write can be saved after it. The code `saved_answer_unavailable` means "saved,
    answer unavailable", and an SDK never reports it as "not saved". An error code that the SDK does not know means
    that the write can be saved. Say which part of an error can have data of the server, so that nobody writes it to a
    log.
11. **What other tools can see.** Say what a log, an error tool or a monitoring tool can show of the token and the
    data.
12. **Files.** The name comes from the person who saved the file. It is not a safe path, so the program chooses the
    path.
13. **Limits.** The times, the number of connections, the largest request, answer and file, and what the SDK repeats
    by itself.
14. **Examples.** A test runs each example, or the page gives the reason why not. The examples use the demo shop from
    `honk demo`, so the answers of all SDKs can be compared. Copy the text of an answer or an error from a run. An
    example handles its error, also when this makes it longer.

Before a release, read the documents together with the [writing guide](../writing-guide.md).

## What differs between the languages

| Language | Also explain |
| --- | --- |
| Java | how to close the client and its answers, if several threads can share a client, and the exact type for decimals |
| Python | the normal and the async client, closing with `with`, and that a `float` is not exact |
| JavaScript | that it runs in Node.js and not in a browser, and that a `number` is exact only up to 2^53 - 1 |
| TypeScript | the same package as JavaScript: how to give the rows a type, and that nothing checks this type at run time |
| Go | the context that stops a call, comparing errors, and closing the client |
| Rust | the difference between the SDK for a server and the crate `honk-core`, which opens the file itself |

JavaScript and TypeScript have one package and one set of documents, which also say:

- Use the client only on a server. Never put a token into code for a browser, because each visitor can read it there.
- A monitoring tool in the same process can see the header `Authorization`, and so the token.
- With Node.js 26, use 26.15.1 or later.
