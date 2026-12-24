# LobsterDB for Go

A client for a [LobsterDB server](../../docs/server.md). It uses only the standard library.

It needs Go 1.26.12, or 1.27.5 for Go 1.27. The protection of TLS and HTTP comes from the standard library, and
older versions have known defects there. So build your program with one of these versions or a later patch.

There is no release yet. The names can change until the API contract of the server is final, and a query cannot
take parameters yet. Do not put text from a person into a query until then.

## Query

Make a token with the role `read`, and put it into the variable `LOBSTER_TOKEN` from your secret store. The client
does not read the variable itself.

```go
db, err := lobsterdb.New("http://127.0.0.1:7600", os.Getenv("LOBSTER_TOKEN"))
if err != nil {
	log.Fatal(err)
}
defer db.Close()
result, err := db.Query(context.Background(), lobsterdb.Query{
	Text: "products | sort -price | take 2 | select name, price",
})
if err != nil {
	log.Fatal(err)
}
for _, row := range result.Rows {
	fmt.Println(row[0], row[1])
}
```

Plain `http` works only for `127.0.0.0/8` and `[::1]`. The name `localhost` is always `127.0.0.1` there. Each other
server needs `https`. For a private certificate, give its authority to `WithRootCAs`. No option turns the check of a
certificate off.

`result.Records()` gives maps from the name of a column to its value. `result.Stats.Truncated` is true when the limit
of rows removed some. Decimal and money values have the type `Decimal`, which is exact.

## Write

All changes of one call are saved, or none. This needs a token with the role `write`.

```go
db, err := lobsterdb.New("http://127.0.0.1:7600", os.Getenv("LOBSTER_TOKEN"))
if err != nil {
	log.Fatal(err)
}
defer db.Close()
price, err := lobsterdb.ParseDecimal("24.50")
if err != nil {
	log.Fatal(err)
}
saved, err := db.Write(context.Background(), []lobsterdb.Change{
	lobsterdb.Insert("products", lobsterdb.Record{"name": "Lamp", "price": price}),
}, &lobsterdb.WriteOptions{Reason: "new in the shop"})
if errors.Is(err, lobsterdb.ErrUnknownOutcome) {
	log.Fatal("The lamp can be saved or not. Look before you send it again.")
}
if err != nil {
	log.Fatal(err)
}
fmt.Println(len(saved.InsertedIDs))
```

`DryRun` takes the same changes, saves nothing and shows each record before and after.

## Files

`DownloadFile` returns the bytes and does not write to the disk. The name of the file comes from the person who saved
it, so choose the path yourself.

```go
db, err := lobsterdb.New("http://127.0.0.1:7600", os.Getenv("LOBSTER_TOKEN"))
if err != nil {
	log.Fatal(err)
}
defer db.Close()
file, err := db.DownloadFile(context.Background(),
	lobsterdb.FilePlace{Collection: "products", ID: 1, Field: "manual"})
if err != nil {
	log.Fatal(err)
}
// O_EXCL does not replace a file that exists.
out, err := os.OpenFile("manual.txt", os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0o600)
if err != nil {
	log.Fatal(err)
}
if _, err = out.Write(file.Content); err != nil {
	log.Fatal(err)
}
if err = out.Close(); err != nil {
	log.Fatal(err)
}
```

`UploadFile` sends the name of the file in the address, because the server needs it there now. A proxy can write
addresses to its log.

## Errors

Each error is an `*Error`. Compare its kind with `errors.Is`:

| Kind | Meaning |
| --- | --- |
| `ErrConfig` | The address, the token or an option is not valid |
| `ErrRequest` | The client or the server refused the input. Nothing was saved |
| `ErrAuth` | The token is not valid, or its role does not permit the call |
| `ErrConnection` | There is no connection, or it broke |
| `ErrTimeout` | There was no answer in time, or the caller stopped the call |
| `ErrBusy` | The server has no place for the call now |
| `ErrServer` | The server failed |
| `ErrProtocol` | The answer is not one of a LobsterDB server, or it is too large |
| `ErrUnknownOutcome` | A write was sent, and there is no clear answer. It can be saved |

The text of an error has no value and no token. `ServerMessage` returns the text of the server, which can have
values. Do not log it.

`fmt` and `log/slog` show only a summary of a query, a record, a result and an error. JSON shows the values, because a
program needs them. So a log that writes a struct of yours as JSON also writes a `Result` in it.

## Limits

| Limit | Value |
| --- | --- |
| A new connection, and again its TLS handshake | 5 s, or `WithConnectTimeout` |
| A call with its repetitions | 40 s, or `WithTimeout` |
| A call with a file | 150 s, or `WithTimeout` |
| A request | 4 MiB |
| A file | 25 MiB |
| An answer | 17 MiB, 100,000 rows and 4,000,000 values |
| Connections at the same time | 64 |

The client repeats `Describe`, `Query`, `History`, `DownloadFile` and `Health` at most twice after a broken
connection or a busy server. It never repeats a write.

It ignores the variables for a proxy, such as `HTTPS_PROXY`, and has no option for one.

## Tests

`LOBSTER_BIN` is the `lobster` program for the tests with a real server. Without it, they are skipped.

```bash
LOBSTER_BIN="$PWD/../../target/release/lobster" go test -race .
```
