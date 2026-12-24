// Package lobsterdb is the client for a LobsterDB server. It uses only the standard library.
//
//	db, err := lobsterdb.New("https://db.example.com", os.Getenv("LOBSTER_TOKEN"))
//	result, err := db.Query(ctx, lobsterdb.Query{Text: "orders | sort -total | take 10"})
//
// A [Client] is safe for many goroutines. Make one, and use it for the life of the program.
//
// The client repeats a read after a broken connection or a busy server. It never repeats a write:
// when the answer to a write is lost, the error is [ErrUnknownOutcome].
//
// It connects only to the given address, uses no proxy, follows no redirect and always checks the
// certificate. Plain http works only for this computer.
package lobsterdb

import (
	"context"
	"crypto/x509"
	"encoding/json"
	"errors"
	"fmt"
	"log/slog"
	"mime"
	"net/http"
	"net/url"
	"strconv"
	"strings"
	"time"
	"unicode/utf8"
)

const (
	maxRequest     = 4 << 20
	maxResponse    = 17 << 20 // The server stops at 16 MiB.
	maxFile        = 25 << 20
	connectTimeout = 5 * time.Second
	// The server gives a query 30 s, and can wait 10 s for a place before it.
	callTimeout = 40 * time.Second
	// The server gives the bytes of a file 120 s.
	fileTimeout = 150 * time.Second

	typeJSON = "application/json"
	typeFile = "application/octet-stream"
	typeText = "text/plain"
)

// Client talks to one server.
type Client struct{ calls *transport }

// Format hides the address and the token for each verb.
func (c *Client) Format(f fmt.State, _ rune) { hidden(f, "lobsterdb.Client") }

// LogValue hides them in log/slog.
func (c *Client) LogValue() slog.Value { return slog.StringValue("lobsterdb.Client") }

type settings struct {
	connect, call, file time.Duration
	roots               *x509.CertPool
}

// Option changes a setting of a new [Client].
type Option func(*settings) error

// WithTimeout sets the time for each call, with its repetitions. The usual time is 40 s, and 150 s for
// a file. A context can make it shorter.
func WithTimeout(d time.Duration) Option {
	return func(s *settings) error {
		if d <= 0 {
			return refuseConfig("the timeout must be more than 0")
		}
		s.call, s.file = d, d
		return nil
	}
}

// WithConnectTimeout sets the time for a connection, and again for its TLS handshake. The usual time
// is 5 s.
func WithConnectTimeout(d time.Duration) Option {
	return func(s *settings) error {
		if d <= 0 {
			return refuseConfig("the timeout must be more than 0")
		}
		s.connect = d
		return nil
	}
}

// WithRootCAs trusts only the certificate authorities in this PEM text, and not those of the system.
// Use it for a server with a private certificate.
func WithRootCAs(pem []byte) Option {
	return func(s *settings) error {
		s.roots = x509.NewCertPool()
		if !s.roots.AppendCertsFromPEM(pem) {
			return refuseConfig("the PEM text has no certificate")
		}
		return nil
	}
}

// New makes a client. It does not connect yet. The address is https://HOST[:PORT], or http:// with
// 127.0.0.1 or [::1]. The name localhost is 127.0.0.1.
func New(address, token string, options ...Option) (*Client, error) {
	scheme, host, err := parseAddress(address)
	if err != nil {
		return nil, err
	}
	if err := checkToken(token); err != nil {
		return nil, err
	}
	set := settings{connect: connectTimeout, call: callTimeout, file: fileTimeout}
	for _, option := range options {
		if err := option(&set); err != nil {
			return nil, err
		}
	}
	return &Client{newTransport(scheme, host, token, set)}, nil
}

// Close closes the connections that no call uses.
func (c *Client) Close() { c.calls.http.CloseIdleConnections() }

// Describe returns the collections and their fields as text for people and agents.
func (c *Client) Describe(ctx context.Context) (string, error) {
	answer, err := c.calls.do(ctx, call{
		op: "describe", method: http.MethodGet, path: "/v1/describe", want: typeText,
		max: maxResponse, isRead: true, canRepeat: true,
	})
	return string(answer.body), err
}

// Query runs a query.
func (c *Client) Query(ctx context.Context, query Query) (*Result, error) {
	if len(query.Params) > 0 {
		return nil, ErrParamsNotSupported
	}
	if query.MaxRows < 0 {
		return nil, refuse("MaxRows must not be negative")
	}
	request := map[string]any{"query": query.Text}
	if query.MaxRows > 0 {
		request["max_rows"] = query.MaxRows
	}
	if query.Zone != "" {
		request["zone"] = query.Zone
	}
	body, err := c.postJSON(ctx, call{
		op: "query", path: "/v1/query", isRead: true, canRepeat: true,
	}, request)
	if err != nil {
		return nil, err
	}
	return decodeResult(body)
}

// Write saves all changes, or none of them. It returns when they are on the disk. options can be nil.
func (c *Client) Write(
	ctx context.Context, changes []Change, options *WriteOptions,
) (*WriteResult, error) {
	request, err := writeRequest(changes, options, false)
	if err != nil {
		return nil, err
	}
	body, err := c.postJSON(ctx, call{op: "write", path: "/v1/write"}, request)
	if err != nil {
		return nil, err
	}
	var answer struct {
		Committed   bool            `json:"committed"`
		InsertedIDs json.RawMessage `json:"inserted_ids"`
		Change      int64           `json:"change"`
		Defaults    json.RawMessage `json:"defaults"`
		Triggers    json.RawMessage `json:"triggers"`
	}
	if decode("write", body, &answer) != nil || !answer.Committed {
		return nil, unknown(notLobster("write"))
	}
	ids, ok := list[int64](answer.InsertedIDs, len(changes))
	if !ok {
		return nil, unknown(notLobster("write"))
	}
	return &WriteResult{ids, answer.Change, answer.Defaults, answer.Triggers}, nil
}

// DryRun checks the changes and shows what they would do. It saves nothing. options can be nil.
func (c *Client) DryRun(
	ctx context.Context, changes []Change, options *WriteOptions,
) (*DryRunResult, error) {
	request, err := writeRequest(changes, options, true)
	if err != nil {
		return nil, err
	}
	body, err := c.postJSON(ctx, call{op: "dry run", path: "/v1/write", isRead: true}, request)
	if err != nil {
		return nil, err
	}
	var answer struct {
		Committed bool            `json:"committed"`
		DryRun    bool            `json:"dry_run"`
		Records   json.RawMessage `json:"records"`
		More      int64           `json:"more"`
		Triggers  json.RawMessage `json:"triggers"`
	}
	if decode("dry run", body, &answer) != nil || answer.Committed || !answer.DryRun {
		// This server perhaps does not know dry_run, and saved the changes.
		return nil, unknown(notLobster("dry run"))
	}
	records, ok := list[RecordChange](answer.Records, maxEntries)
	if !ok {
		return nil, notLobster("dry run")
	}
	return &DryRunResult{records, answer.More, answer.Triggers}, nil
}

func writeRequest(changes []Change, options *WriteOptions, isDryRun bool) (map[string]any, error) {
	list := make([]any, len(changes))
	for i, change := range changes {
		encoded, err := encodeChange(change)
		var wrong *Error
		if errors.As(err, &wrong) {
			return nil, refuse(fmt.Sprintf("change %d: %s", i+1, wrong.reason))
		}
		list[i] = encoded
	}
	request := map[string]any{"changes": list}
	if isDryRun {
		request["dry_run"] = true
	}
	if options != nil && options.Reason != "" {
		request["reason"] = options.Reason
	}
	return request, nil
}

// History shows who changed what. It needs a token with the role write.
func (c *Client) History(ctx context.Context, part HistoryRequest) (*History, error) {
	request := map[string]any{}
	if part.Collection != "" {
		request["collection"] = part.Collection
	}
	numbers := map[string]int64{
		"id": part.ID, "change": part.Change, "before": part.Before, "limit": int64(part.Limit),
	}
	for name, number := range numbers {
		if number < 0 {
			return nil, refuse("a number of a history request must not be negative")
		}
		if number > 0 {
			request[name] = number
		}
	}
	body, err := c.postJSON(ctx, call{
		op: "history", path: "/v1/history", isRead: true, canRepeat: true,
	}, request)
	if err != nil {
		return nil, err
	}
	if part.Change > 0 {
		var answer struct {
			HistoryEntry
			States json.RawMessage `json:"states"`
			More   int64           `json:"more"`
		}
		if err := decode("history", body, &answer); err != nil {
			return nil, err
		}
		states, ok := list[RecordChange](answer.States, maxEntries)
		if !ok {
			return nil, notLobster("history")
		}
		return &History{[]HistoryEntry{answer.HistoryEntry}, states, answer.More}, nil
	}
	var answer struct {
		Changes json.RawMessage `json:"changes"`
		More    int64           `json:"more"`
	}
	if err := decode("history", body, &answer); err != nil {
		return nil, err
	}
	changes, ok := list[HistoryEntry](answer.Changes, maxEntries)
	if !ok {
		return nil, notLobster("history")
	}
	return &History{Changes: changes, More: answer.More}, nil
}

// UploadFile saves a file in a record that exists. It returns the number of the change in the history,
// or 0 when the database keeps none.
//
// This call can change: the server takes the name of the file in the address now, and a proxy can write
// addresses to its log.
func (c *Client) UploadFile(ctx context.Context, place FilePlace, file NewFile) (int64, error) {
	query, err := placeQuery(place)
	if err != nil {
		return 0, err
	}
	if !isFileName(file.Name) {
		return 0, refuse("the name of the file is not valid")
	}
	if len(file.Content) > maxFile {
		return 0, refuse("a file can have at most 25 MiB")
	}
	query.Set("name", file.Name)
	if file.Type != "" {
		if !isPlain(file.Type) {
			return 0, refuse("the media type is not valid")
		}
		query.Set("type", file.Type)
	}
	answer, err := c.calls.do(ctx, call{
		op: "upload", method: http.MethodPut, path: "/v1/file", query: query, body: file.Content,
		sends: typeFile, want: typeJSON, max: maxResponse, isFile: true,
	})
	if err != nil {
		return 0, err
	}
	var saved struct {
		Committed bool  `json:"committed"`
		Change    int64 `json:"change"`
	}
	if decode("upload", answer.body, &saved) != nil || !saved.Committed {
		return 0, unknown(notLobster("upload"))
	}
	return saved.Change, nil
}

// DownloadFile returns the file of a record in memory. It saves nothing: choose the path yourself, and
// do not make it from File.Name, which comes from the person who saved the file.
func (c *Client) DownloadFile(ctx context.Context, place FilePlace) (*File, error) {
	query, err := placeQuery(place)
	if err != nil {
		return nil, err
	}
	answer, err := c.calls.do(ctx, call{
		op: "download", method: http.MethodGet, path: "/v1/file", query: query, want: typeFile,
		max: maxFile, isFile: true, isRead: true, canRepeat: true,
	})
	if err != nil {
		return nil, err
	}
	_, parts, err := mime.ParseMediaType(answer.header.Get("Content-Disposition"))
	if err != nil || !isFileName(parts["filename"]) {
		return nil, protocolError("download", "the answer has no valid file name")
	}
	return &File{parts["filename"], answer.body}, nil
}

func placeQuery(place FilePlace) (url.Values, error) {
	if !isPlain(place.Collection) || !isPlain(place.Field) || place.ID <= 0 {
		return nil, refuse("a file needs a collection, an id and a field")
	}
	return url.Values{
		"collection": {place.Collection},
		"id":         {strconv.FormatInt(place.ID, 10)},
		"field":      {place.Field},
	}, nil
}

// isFileName refuses names that could be a path when somebody saves the file.
func isFileName(name string) bool {
	return isPlain(name) && !strings.ContainsAny(name, `/\:`) && strings.Trim(name, " .") != ""
}

// Backup makes a complete copy on the server. It needs a token with the role admin.
func (c *Client) Backup(ctx context.Context) (*Backup, error) {
	answer, err := c.calls.do(ctx, call{
		op: "backup", method: http.MethodPost, path: "/v1/backup", want: typeJSON, max: maxResponse,
	})
	if err != nil {
		return nil, err
	}
	var backup Backup
	if decode("backup", answer.body, &backup) != nil || backup.File == "" {
		return nil, unknown(notLobster("backup"))
	}
	return &backup, nil
}

// Health returns nil while the server runs. It does not send the token.
func (c *Client) Health(ctx context.Context) error {
	_, err := c.calls.do(ctx, call{
		op: "health", method: http.MethodGet, path: "/healthz", want: typeText, max: 1 << 10,
		isRead: true, canRepeat: true, isPublic: true,
	})
	return err
}

// Ready returns true when the server can answer queries. It does not send the token, and it does not
// repeat the call: "not ready" is an answer.
func (c *Client) Ready(ctx context.Context) (bool, error) {
	_, err := c.calls.do(ctx, call{
		op: "ready", method: http.MethodGet, path: "/readyz", want: typeText, max: 1 << 10,
		isRead: true, isPublic: true,
	})
	if errors.Is(err, ErrBusy) {
		return false, nil
	}
	return err == nil, err
}

func (c *Client) postJSON(ctx context.Context, call call, request map[string]any) ([]byte, error) {
	if !isText(request) {
		return nil, refuse("a text is not valid UTF-8")
	}
	body, err := json.Marshal(request)
	if err != nil {
		// The error of the library can have a part of a value.
		return nil, refuse("the request is not valid JSON")
	}
	if len(body) > maxRequest {
		return nil, refuse("a request can have at most 4 MiB")
	}
	call.method, call.body, call.max = http.MethodPost, body, maxResponse
	call.sends, call.want = typeJSON, typeJSON
	answer, err := c.calls.do(ctx, call)
	return answer.body, err
}

// decode reads JSON. The error does not have a part of it.
func decode(op string, body []byte, into any) error {
	if !utf8.Valid(body) || !isShallow(body) || json.Unmarshal(body, into) != nil {
		return notLobster(op)
	}
	return nil
}
