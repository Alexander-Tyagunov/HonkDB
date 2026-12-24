# Java

The Java client lets a Java program use a database through `lobster serve`. It sends queries and writes, saves and reads
files, and shows the history. It uses only the library of Java.

**There is no release yet**, so this page has no command to install it. The names in the client can change until then.

The client has its own repository, [lobsterdb-java](https://github.com/Alexander-Tyagunov/lobsterdb-java). Its
[guide](https://github.com/Alexander-Tyagunov/lobsterdb-java/blob/main/docs/guide.md) has the detailed documents, with
examples. The repository is private until the release, so you need access to open these links.

The client needs a server that has version 1 of the [API](../api/README.md) and sends the header
`Lobster-Request-Check` back. LobsterDB 0.2.0 does this. Only some builds with the number 0.1.0 do it, and the client
refuses the answers of the others. The tests of the client ran with such a build of 0.1.0, and not yet with 0.2.0.

## Java version

The client needs Java 17 or later. It uses the TLS of the JDK, so the security fixes of the JDK protect it too. Run your
program with 17.0.21, 21.0.13, 25.0.5 or 27.0.1, or a later patch of one of them. The client also works with earlier
patches without a warning, so look at the version yourself:

```bash
java -version
```

## The token

- Make a token with the role `read`, see [Tokens](../server.md#tokens). Use the role `write` only for a program that
  changes data.
- Your program reads the token from your store for secrets, for example through an environment variable, and gives it to
  the client. The client does not read a variable by itself.
- Never put the token in code, in an address, in the arguments of a command or in a file of the project.
- The text of an error has no token. The client gives you the text of the server separately, and it can have names from
  your data. Do not write that text to a log.

## The connection

- For another computer, use `https://`. The client always checks the certificate, and no option turns this off. It can
  trust the certificate of your own authority.
- Use plain `http` only on the same computer, and start the server before the client. On a computer that other people
  use, don't leave a client running while the server is stopped. The usual address is `http://127.0.0.1:7600`.
- The client uses no proxy, also when a setting of the JVM such as `https.proxyHost` names one. It follows no redirect.
- Many threads can share one client. Close it at the end of the program.

## Queries and writes

- Give each value as a [parameter](../lobsterquery.md#parameters), and never put it into the text of the query.
- `BigDecimal` keeps each digit of an amount. A `double` does not, so do not use it for money.
- The client never sends a write again. After a broken connection, a write can be saved or not, and the client has an
  error of its own for this. Look at the data before you send the write again.
