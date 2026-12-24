package lobsterdb

import (
	"encoding/json"
	"fmt"
	"io"
	"time"
)

// The names in this file can change until the API contract of the server is final.

// hidden writes a summary for each verb of fmt, so that %v, %+v and %#v cannot show data.
func hidden(f fmt.State, summary string) { _, _ = io.WriteString(f, summary) }

// Query is a query with its limits.
type Query struct {
	// Text is a query in LobsterQuery. Never put a value from a user into it.
	Text string
	// Params has the values for the names in Text, such as $status.
	//
	// The server does not support parameters yet. Until it does, a query with Params returns
	// [ErrParamsNotSupported], and nothing is sent.
	Params map[string]any
	// MaxRows limits the rows of the result. 0 means the default of the server.
	MaxRows int
	// Zone is the time zone of this query, such as "Europe/Berlin". Empty means that of the database.
	Zone string
}

// Format hides the text and the values.
func (q Query) Format(f fmt.State, _ rune) {
	hidden(f, fmt.Sprintf("Query(%d bytes, %d params)", len(q.Text), len(q.Params)))
}

// Result is the answer to a query.
type Result struct {
	Columns []string
	// Types has the type of each column, such as "int" or "link customers".
	Types []string
	// Rows has one value for each column:
	//
	//	int, link        int64
	//	float            float64
	//	decimal, money   Decimal
	//	bool             bool
	//	string, choice   string
	//	date             Date
	//	timestamp        time.Time in UTC
	//	appointment      Appointment
	//	file             FileInfo
	//	json             json.RawMessage, also for a type that this version does not know
	//
	// Null is nil for each type.
	Rows  [][]any
	Stats Stats
}

// Records returns each row as a map from the name of its column. It fails when two columns have the
// same name, because one of them would be lost.
func (r *Result) Records() ([]Record, error) {
	names := make(map[string]bool, len(r.Columns))
	for _, name := range r.Columns {
		if names[name] {
			return nil, refuse("two columns of the result have the same name")
		}
		names[name] = true
	}
	records := make([]Record, len(r.Rows))
	for i, row := range r.Rows {
		records[i] = make(Record, len(row))
		for c, value := range row {
			records[i][r.Columns[c]] = value
		}
	}
	return records, nil
}

// Format hides the rows.
func (r Result) Format(f fmt.State, _ rune) {
	hidden(f, fmt.Sprintf("Result(%d columns, %d rows)", len(r.Columns), len(r.Rows)))
}

// Stats tells how the server ran a query.
type Stats struct {
	Plan    string
	Rows    int64
	Scanned int64
	// Truncated is true when the limit of rows removed rows from the result.
	Truncated bool
	Elapsed   time.Duration
}

// Format hides the plan, which can have names from the query.
func (s Stats) Format(f fmt.State, _ rune) {
	hidden(f, fmt.Sprintf("Stats(%d rows, truncated: %t)", s.Rows, s.Truncated))
}

// Record has the values of the fields of a record. A value is nil, bool, an integer, a float, string,
// [Decimal], [Date], [Appointment], [NewFile], time.Time or json.RawMessage.
//
// A float is not exact. Use [Decimal] for decimal and money fields. A time keeps its microseconds.
type Record map[string]any

// Format hides the values.
func (r Record) Format(f fmt.State, _ rune) { hidden(f, fmt.Sprintf("Record(%d fields)", len(r))) }

// Change is one operation of a write. Make it with [Insert], [Update], [Delete], [Undo] or [Operation].
type Change struct {
	op   string
	args map[string]any
}

// Format hides the values.
func (c Change) Format(f fmt.State, _ rune) { hidden(f, "Change") }

// Insert adds a record.
func Insert(collection string, record Record) Change {
	return Change{"insert", map[string]any{"collection": collection, "record": record}}
}

// Update changes the given fields of a record.
func Update(collection string, id int64, record Record) Change {
	return Change{"update", map[string]any{"collection": collection, "id": id, "record": record}}
}

// Delete removes a record.
func Delete(collection string, id int64) Change {
	return Change{"delete", map[string]any{"collection": collection, "id": id}}
}

// Undo takes back an earlier change.
func Undo(change int64) Change { return Change{"undo", map[string]any{"change": change}} }

// Operation is any other operation of the server, such as "create_collection", with its members. A
// member can have the values of a [Record], and also a []any or a map[string]any.
func Operation(op string, args map[string]any) Change { return Change{op, args} }

// WriteOptions are the optional parts of a write.
type WriteOptions struct {
	// Reason tells others in the history why the change was made.
	Reason string
}

// Format hides the reason.
func (WriteOptions) Format(f fmt.State, _ rune) { hidden(f, "WriteOptions") }

// WriteResult is the answer to a write that is on the disk.
type WriteResult struct {
	InsertedIDs []int64
	// Change is the number in the history, or 0 when the database keeps none or nothing changed.
	Change int64
	// Defaults has the values that the server added to new records, as JSON.
	Defaults json.RawMessage
	// Triggers has the triggers that ran, as JSON.
	Triggers json.RawMessage
}

// Format hides the values.
func (r WriteResult) Format(f fmt.State, _ rune) {
	hidden(f, fmt.Sprintf("WriteResult(change %d, %d new records)", r.Change, len(r.InsertedIDs)))
}

// DryRunResult is what a write would do.
type DryRunResult struct {
	Records []RecordChange
	// More is the number of records that are not in Records.
	More int64
	// Triggers has the triggers that ran, as JSON.
	Triggers json.RawMessage
}

// Format hides the values.
func (r DryRunResult) Format(f fmt.State, _ rune) {
	hidden(f, fmt.Sprintf("DryRunResult(%d records, %d more)", len(r.Records), r.More))
}

// RecordChange is a record before and after a change. Each side is an object, null when there is no
// record, or "purged".
type RecordChange struct {
	Collection string          `json:"collection"`
	ID         int64           `json:"id"`
	Before     json.RawMessage `json:"before"`
	After      json.RawMessage `json:"after"`
}

// Format hides the values.
func (r RecordChange) Format(f fmt.State, _ rune) { hidden(f, fmt.Sprintf("RecordChange(%d)", r.ID)) }

// HistoryRequest selects a part of the history. The zero value gives the last changes.
type HistoryRequest struct {
	// Collection and ID select the changes of one record.
	Collection string
	ID         int64
	// Change selects the records of one change.
	Change int64
	// Before selects changes before this number.
	Before int64
	// Limit is the most entries. 0 means the default of the server.
	Limit int
}

// History is a part of the history, with the newest change first.
type History struct {
	Changes []HistoryEntry
	// Records has the records of one change, when the request selected a change.
	Records []RecordChange
	// More is the number of entries that are not in the answer.
	More int64
}

// Format hides the values.
func (h History) Format(f fmt.State, _ rune) {
	hidden(f, fmt.Sprintf("History(%d changes, %d records)", len(h.Changes), len(h.Records)))
}

// HistoryEntry is one change.
type HistoryEntry struct {
	Change  int64     `json:"change"`
	At      time.Time `json:"at"`
	By      string    `json:"by"`
	Reason  string    `json:"reason"`
	Undoes  int64     `json:"undoes"`
	Records int64     `json:"records"`
	Schema  bool      `json:"schema"`
	// Before and After are only in the changes of one record.
	Before json.RawMessage `json:"before"`
	After  json.RawMessage `json:"after"`
}

// Format hides the values.
func (h HistoryEntry) Format(f fmt.State, _ rune) {
	hidden(f, fmt.Sprintf("HistoryEntry(%d)", h.Change))
}

// FilePlace is a field of the type file in a record.
type FilePlace struct {
	Collection string
	ID         int64
	Field      string
}

// NewFile is a file to save.
type NewFile struct {
	Name string
	// Type is the media type. Empty means that the server takes it from the name.
	Type    string
	Content []byte
}

// Format hides the name and the content.
func (n NewFile) Format(f fmt.State, _ rune) {
	hidden(f, fmt.Sprintf("NewFile(%d bytes)", len(n.Content)))
}

// File is a file from the database. Its name and content come from the person who saved it.
type File struct {
	Name    string
	Content []byte
}

// Format hides the name and the content.
func (n File) Format(f fmt.State, _ rune) { hidden(f, fmt.Sprintf("File(%d bytes)", len(n.Content))) }

// FileInfo describes a file in the result of a query.
type FileInfo struct {
	Name string `json:"name"`
	Type string `json:"type"`
	Size int64  `json:"size"`
}

// Format hides the name.
func (i FileInfo) Format(f fmt.State, _ rune) { hidden(f, fmt.Sprintf("FileInfo(%d bytes)", i.Size)) }

// Backup is a complete copy of the database on the server.
type Backup struct {
	File    string `json:"file"`
	Records int64  `json:"records"`
}
