# LobsterDB for Go

A client for a [LobsterDB server](../../docs/server.md). It uses only the standard library.

It needs Go 1.26.12, or 1.27.5 for Go 1.27. The protection of TLS and HTTP comes from the standard library, and
older versions have known defects there. So build your program with one of these versions or a later patch.

There is no release yet, and the names can change until then. It follows version 1 of the
[API contract](../../docs/api/README.md), and it refuses the answers of an older server.

## Query

Make a token with the role `read`, and put it into the variable `LOBSTER_TOKEN` from your secret store. The client
does not read the variable itself.

```go
db, err := lobsterdb.New("http://127.0.0.1:7600", os.Getenv("LOBSTER_TOKEN"))
if err != nil {
	log.Fatal(err)
}
defer db.Close()
least, err := lobsterdb.ParseDecimal("5.00")
if err != nil {
	log.Fatal(err)
}
result, err := db.Query(context.Background(), lobsterdb.Query{
	Text:   "products | where price > $least | sort -price | select name, price",
	Params: map[string]any{"least": least},
})
if err != nil {
	log.Fatal(err)
}
for _, row := range result.Rows {
	fmt.Println(row[0], row[1])
}
```

Give each value in `Params`, and never put one into `Text`. The server puts it in the place of its `$name` after it
has read the query, so a value cannot change the query.

`result.Records()` gives maps from the name of a column to its value. `result.Stats.Truncated` is true when the limit
of rows removed some. `result.RequestID` finds the call in the
log of the server.

## Values

| Type of LobsterDB | In a result and a record | For a field in `Params` |
| --- | --- | --- |
| `string`, `choice` | `string` | `string`, or `Choice("new")` |
| `bool` | `bool` | `bool` |
| `int` | `int64` | each integer of Go |
| `float` | `float64` | `float64` |
| `decimal` | `Decimal` | `Decimal` |
| `money EUR` | `Decimal`. The currency is in `result.Types` | `Money("EUR", amount)` |
| `link customers` | `int64`, the id | `Link("customers", id)` |
| `date` | `Date` | `Date` |
| `timestamp` | `time.Time`, in UTC | `time.Time` |
| `appointment` | `Appointment` | `Appointment` |
| `file` | `FileInfo`. `NewFile` in a write | not possible |
| `json` | `json.RawMessage` | not possible |
| no value | `nil` | `nil` |

`Decimal` and `int64` keep each digit. Do not make a `float64` from an amount of money. For `in $name`, give a
`[]any`, `[]string` or `[]int64`.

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
changes := []lobsterdb.Change{
	lobsterdb.Insert("products", lobsterdb.Record{"name": "Lamp", "price": price}),
	lobsterdb.Update("products", 1, lobsterdb.Record{"price": price}),
	lobsterdb.Delete("products", 2),
}
preview, err := db.DryRun(context.Background(), changes, nil)
if err != nil {
	log.Fatal(err)
}
fmt.Println(len(preview.Records))
saved, err := db.Write(context.Background(), changes, &lobsterdb.WriteOptions{Reason: "new prices"})
if errors.Is(err, lobsterdb.ErrUnknownOutcome) {
	log.Fatal("The changes can be saved or not. Look before you send them again.")
}
if err != nil {
	log.Fatal(err)
}
fmt.Println(len(saved.InsertedIDs))
```

`DryRun` saves nothing and shows each record before and after.

After `ErrUnknownOutcome`, the changes can be saved or not. Find out with a query for something that only this write
has, such as the number of an order. Send the changes again only when it is not there.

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

`UploadFile` sends the name of the file in a header and not in the address, because a proxy can write addresses to its
log. It refuses a name that could be a path, and one with characters that nobody sees.

## Errors

Each error is an `*Error`. Compare its kind with `errors.Is`:

| Kind | Meaning |
| --- | --- |
| `ErrConfig` | The address, the token or an option is not valid. Nothing was sent |
| `ErrRequest` | The client or the server refused the input. Nothing was saved |
| `ErrAuth` | The token is not valid, or its role does not permit the call |
| `ErrConnection` | There is no connection, or it broke. A write was not sent |
| `ErrTimeout` | There was no answer in time, or the context stopped the call. No write was saved |
| `ErrBusy` | The server has no place for the call now. Nothing was saved |
| `ErrServer` | The server failed. After a write, this is only a full disk, and nothing was saved |
| `ErrProtocol` | The answer is not one of a LobsterDB server, or it is too large |
| `ErrUnknownOutcome` | A write was sent, and there is no clear answer. It can be saved |

The text of an error has no value and no token. `Code` is the reason for programs, such as `not_unique`, and
`RequestID` finds the call in the log of the server. `Span` is the wrong part of a query, and `Position` is the number
of the wrong change. `ServerMessage` returns the text of the server. Do not log it: it can have names from your
request.

After a write, only an answer of the server itself with a code tells that nothing was saved. Each other answer, such
as a `503` of a proxy, is `ErrUnknownOutcome`.

`fmt` and `log/slog` show only a summary of a query, a record, a result and an error. JSON shows the values, because a
program needs them. So a log that writes a struct of yours as JSON also writes a `Result` in it.

## Connection

Plain `http` works only for `127.0.0.0/8` and `[::1]`. The name `localhost` is always `127.0.0.1` there. Each other
server needs `https`. For a private certificate, give its authority to `WithRootCAs`. No option turns the check of a
certificate off.

A `Client` is safe for many goroutines and has at most 64 connections. Make one, and call `Close` at the end. The
context of a call stops it, also while it waits for the server.

It ignores the variables for a proxy, such as `HTTPS_PROXY`, and has no option for one.

## Limits

| Limit | Value |
| --- | --- |
| A new connection, and again its TLS handshake | 5 s, or `WithConnectTimeout` |
| A call with its repetitions | 40 s, or `WithTimeout` |
| A call with a file | 150 s, or `WithTimeout` |
| A request | 4 MiB |
| A file | 25 MiB |
| Parameters of a query, and values of a list | 1000, and 10,000 |
| Levels of lists and objects in a request | 64 |
| An answer | 17 MiB, 100,000 rows and 4,000,000 values |

The client repeats `Describe`, `Query`, `History`, `DownloadFile` and `Health` at most twice after a broken
connection or a busy server. It never repeats a write or a dry run.

## Tests

`LOBSTER_BIN` is the `lobster` program for the tests with a real server. Without it, or with a
server from before the API contract, they are skipped.

```bash
LOBSTER_BIN="$PWD/../../target/release/lobster" go test -race .
```
