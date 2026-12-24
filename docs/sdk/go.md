# Go

The Go client talks to `lobster serve`. It uses only the standard library of Go, and its code is in `sdks/go`.

**There is no release yet.** The names can change until then. The client needs a server that has version 1 of the
[API](../api/README.md). An answer of an older server is an error.

## Go version

Use Go 1.26.12 or a later 1.26, or Go 1.27.5 or later. The client uses the TLS and HTTP of Go, so the security fixes of
Go protect it too. Earlier versions have known vulnerabilities in packages that the client uses, see the
[list of Go](https://pkg.go.dev/vuln/). `go.mod` asks for 1.26.12. It does not refuse 1.27.0 to
1.27.4, so look at the version yourself:

```bash
go version
```

## Install

This page has no command for this. The module is not published, and nobody has tested `go get`.

## Query

Make a token with the role `read`, see [Tokens](../server.md#tokens). Your program needs it in the variable
`LOBSTER_TOKEN`, from your store for secrets. The client does not read the variable by itself.

The three examples on this page are the inside of a function. They use these packages of Go: `context`, `errors`,
`fmt`, `log` and `os`. The name of the client is `lobsterdb`, from
`github.com/Alexander-Tyagunov/LobsterDB/sdks/go`.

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

The example prints the name and the price of each product that costs more than 5.00.

- Give each value in `Params`, and never put one into `Text`. The server reads the query first and then uses the value,
  so a value cannot change the query.
- `result.Records()` gives maps from the name of a column to its value.
- `result.Stats.Truncated` is true when there are more rows than the limit. `MaxRows` in the query sets the limit.
- `Zone` in the query sets its time zone, such as `Europe/Berlin`.

## Values

| LobsterDB | In a result or a record | For a field in `Params` |
| --- | --- | --- |
| `string`, `choice` | `string` | `string`, or `Choice("new")` |
| `bool` | `bool` | `bool` |
| `int` | `int64` | each integer type of Go |
| `float` | `float64` | `float64` |
| `decimal` | `Decimal` | `Decimal` |
| `money EUR` | `Decimal`. The currency is in `result.Types` | `Money("EUR", amount)` |
| `link customers` | `int64`, the id | `Link("customers", id)` |
| `date` | `Date` | `Date` |
| `timestamp` | `time.Time`, in UTC | `time.Time` |
| `appointment` | `Appointment` | `Appointment` |
| `file` | `FileInfo`. In a write, it is `NewFile` | not possible |
| `json` | `json.RawMessage` | not possible |
| null | `nil` | `nil` |

`Decimal` and `int64` keep each digit. A `float64` does not, so do not use it for money. `ParseDecimal` reads a text
such as `24.50`, and `Rat()` gives an exact number for a calculation. A time keeps its microseconds.

The client sends an appointment with its seconds, such as `2027-05-03T09:00:00[Europe/Paris]`. You can leave them out in
`Local`.

For `in $name`, give a `[]any`, a `[]string` or a `[]int64`.

## Write

All changes of one call are saved, or none. This needs a token with the role `write`.

**Warning: this example changes product 1 and deletes item 1.** Try it with the demo shop.

```go
db, err := lobsterdb.New("http://127.0.0.1:7600", os.Getenv("LOBSTER_TOKEN"))
if err != nil {
	log.Fatal(err)
}
defer db.Close()
// Warning: this changes product 1 and deletes item 1. Try it with the demo shop.
price, err := lobsterdb.ParseDecimal("24.50")
if err != nil {
	log.Fatal(err)
}
changes := []lobsterdb.Change{
	lobsterdb.Insert("products", lobsterdb.Record{"name": "Lamp", "price": price}),
	lobsterdb.Update("products", 1, lobsterdb.Record{"price": price}),
	lobsterdb.Delete("items", 1),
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

`DryRun` checks the changes, saves nothing and shows each record before and after. `Reason` is in the
[history](../server.md#history-and-undo), so that others see why.

`Undo` takes back an earlier change. `Operation` sends each other operation of the
[server](../server.md#writes), such as `create_collection`.

### When the answer is lost

After `ErrUnknownOutcome`, the changes can be saved or not. The client never sends a write again. Look for something
that only this write has, such as the number of an order. Send the changes again only when it is not there.

This error wraps no other one. So `errors.Is` with `context.DeadlineExceeded` is false, and a helper that repeats
after a timeout does not repeat the write.

## Files

**This example works only one time with each database**, because it makes the collection `documents` first. It needs a
token with the role `write`. It saves a record with a file, reads the file again and writes it to `bill.txt`, which must
not exist.

```go
db, err := lobsterdb.New("http://127.0.0.1:7600", os.Getenv("LOBSTER_TOKEN"))
if err != nil {
	log.Fatal(err)
}
defer db.Close()
// This makes the collection documents, so it works one time with a database.
documents := lobsterdb.Operation("create_collection", map[string]any{
	"collection": "documents",
	"fields": []any{
		map[string]any{"name": "title", "type": "string"},
		map[string]any{"name": "scan", "type": "file"},
	},
})
scan := lobsterdb.NewFile{Name: "march.txt", Content: []byte("24.50 EUR\n")}
bill := lobsterdb.Insert("documents", lobsterdb.Record{"title": "Bill of March", "scan": scan})
saved, err := db.Write(context.Background(), []lobsterdb.Change{documents, bill}, nil)
if err != nil {
	log.Fatal(err)
}
file, err := db.DownloadFile(context.Background(),
	lobsterdb.FilePlace{Collection: "documents", ID: saved.InsertedIDs[0], Field: "scan"})
if err != nil {
	log.Fatal(err)
}
// O_EXCL does not replace a file that exists.
out, err := os.OpenFile("bill.txt", os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0o600)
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

`DownloadFile` returns the bytes and saves nothing. `file.Name` comes from the person who saved the file, so do not
use it as a path.

`UploadFile` saves a file in a record that exists. It refuses a name that could be a path, and a name with invisible
characters.

## Errors

Each error is an `*Error` and has one kind. Compare the kind with `errors.Is`:

| Kind | Meaning |
| --- | --- |
| `ErrConfig` | the address, the token or an option is not valid. Nothing was sent |
| `ErrRequest` | the client or the server refused the input. Nothing was saved |
| `ErrAuth` | the token is not valid, or its role does not permit the call |
| `ErrConnection` | there is no connection, or it broke. A write was not sent |
| `ErrTimeout` | there was no answer in time, or the context stopped the call. No write was saved |
| `ErrBusy` | the server has no place for the call now. Nothing was saved |
| `ErrServer` | the server failed. After a write, this is only a full disk, and nothing was saved |
| `ErrProtocol` | the answer is not one of this API, or it is too large |
| `ErrUnknownOutcome` | a write was sent, and there is no clear answer. **It can be saved** |

- `Code` is the reason for programs, such as `not_unique`.
- `RequestID` finds the call in the log of the server.
- `Position()` is the number of the wrong change, and `Span()` is the wrong part of the query.
- The text of an error has no value, no token and no address.
- `ServerMessage()` and `ServerHint()` return the text of the server. It can have names of collections, fields and
  choices, and names from your request. Do not log it, and do not show it to other people.

A log with `fmt` or `log/slog` shows only a summary of a query, a record or a result, with two exceptions:

- **JSON shows the values.** So a log that writes your own struct as JSON also writes a `Result` in it.
- `%+v` of your own struct shows the values of a `Query`, `Record` or `Result` in a field whose name starts with a small
  letter.

## Connection

- `http://` works only for this computer: `127.0.0.1` or `[::1]`. For each other server, use `https://`.
- The client connects to `localhost` as `127.0.0.1`, never `::1`.
- Use plain `http` only on the same computer, and start the server before the client. On a computer that other people
  use, don't leave a client running while the server is stopped.
- The client always checks the certificate, and no option turns this off. For a certificate of your own authority, give
  the certificate of the authority to `WithRootCAs`. The client then trusts only this one, and not those of the system.
- It follows no redirect. It uses no proxy, also when a variable such as `HTTPS_PROXY` names one.
- Many goroutines can share one `Client`. Make one, and call `Close` at the end.
- The context of a call can stop it, also while it waits for the server.

The client uses a connection again. With `WithReuseConnections(false)`, each request gets a new connection. This is
slower. Use it for a client that several users share behind a proxy.

`Health` tells if the server runs, and `Ready` if it can answer queries. They do not send the token.

## Limits

| Limit | Value |
| --- | --- |
| Time for a connection, and again for its TLS handshake | 5 s, or `WithConnectTimeout` |
| Time for a call with its repetitions | 40 s, or `WithTimeout` |
| Time for a call with a file | 150 s, or `WithTimeout` |
| Connections | 64 |
| Size of a request | 4 MiB |
| Size of a file | 25 MiB |
| Size of an answer | 17 MiB, with 100,000 rows and 4,000,000 values |
| Parameters of a query | 1,000 |
| Values in the list of a parameter | 10,000 |
| Lists and objects inside of each other, in a request | 64 levels |

After a broken connection or from a busy server, the client repeats a read at most two times. The reads are `Describe`,
`Query`, `History`, `DownloadFile` and `Health`. It repeats no write, no backup and no `DryRun`.

## Tests

The examples come from `sdks/go/example_test.go`. The tests of the client run them against a server with the demo shop,
when they get the program `lobster`. The tests of these documents do not run them.
