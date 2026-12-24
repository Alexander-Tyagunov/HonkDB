package lobsterdb

import (
	"bytes"
	"encoding/json"
	"strconv"
	"strings"
	"time"
)

const (
	// The limits stop an answer whose many small values need far more memory than its bytes. The server
	// gives at most 100,000 rows, 1000 entries of a history and 100 records of a dry run.
	maxRows    = 100_000
	maxValues  = 4_000_000
	maxColumns = 10_000
	maxEntries = 10_000
)

func decodeResult(body []byte) (*Result, error) {
	var answer struct {
		Columns json.RawMessage `json:"columns"`
		Types   json.RawMessage `json:"types"`
		Rows    json.RawMessage `json:"rows"`
		Stats   *struct {
			Plan      string `json:"plan"`
			Rows      int64  `json:"rows"`
			Scanned   int64  `json:"scanned"`
			Truncated *bool  `json:"truncated"`
			Elapsed   int64  `json:"elapsed_us"`
		} `json:"stats"`
	}
	if err := decode("query", body, &answer); err != nil {
		return nil, err
	}
	columns, hasColumns := list[string](answer.Columns, maxColumns)
	types, hasTypes := list[string](answer.Types, maxColumns)
	stats := answer.Stats
	if !hasColumns || !hasTypes || len(columns) != len(types) || stats == nil || stats.Truncated == nil ||
		stats.Rows < 0 || stats.Rows > maxRows || stats.Rows*int64(len(columns)) > maxValues {
		return nil, notLobster("query")
	}
	read := make([]decoder, len(types))
	for i, name := range types {
		read[i] = decoderOf(name)
	}
	rows := make([][]any, 0, stats.Rows)
	hasRows := items(answer.Rows, func(raw []byte) bool {
		if len(rows) == cap(rows) {
			return false
		}
		row := make([]any, 0, len(read))
		isRow := items(raw, func(raw []byte) bool {
			if len(row) == len(read) {
				return false
			}
			if string(raw) == "null" {
				row = append(row, nil)
				return true
			}
			value, ok := read[len(row)](raw)
			row = append(row, value)
			return ok
		})
		rows = append(rows, row)
		return isRow && len(row) == len(read)
	})
	if !hasRows || int64(len(rows)) != stats.Rows {
		return nil, protocolError("query", "the rows do not fit the columns")
	}
	return &Result{columns, types, rows, Stats{
		stats.Plan, stats.Rows, stats.Scanned, *stats.Truncated,
		time.Duration(stats.Elapsed) * time.Microsecond,
	}}, nil
}

// list reads an array with at most max items. ok is false also when there is no array.
func list[T any](raw []byte, max int) (read []T, ok bool) {
	read = []T{}
	ok = items(raw, func(raw []byte) bool {
		if len(read) == max {
			return false
		}
		var item T
		read = append(read, item)
		if string(raw) == "null" || json.Unmarshal(raw, &read[len(read)-1]) != nil {
			return false
		}
		complete, ok := any(read[len(read)-1]).(interface{ isComplete() bool })
		return !ok || complete.isComplete()
	})
	return read, ok
}

func (r RecordChange) isComplete() bool {
	return r.Collection != "" && r.Before != nil && r.After != nil
}

func (h HistoryEntry) isComplete() bool { return h.Change > 0 && !h.At.IsZero() }

// items gives each item of an array to visit, without a copy. The JSON library already checked raw. It
// stops when visit returns false.
func items(raw []byte, visit func([]byte) bool) bool {
	at := afterSpace(raw, 0)
	if at == len(raw) || raw[at] != '[' {
		return false
	}
	at = afterSpace(raw, at+1)
	for raw[at] != ']' {
		end := endOf(raw, at)
		if !visit(raw[at:end:end]) {
			return false
		}
		if at = afterSpace(raw, end); raw[at] == ',' {
			at = afterSpace(raw, at+1)
		}
	}
	return true
}

func afterSpace(raw []byte, at int) int {
	for at < len(raw) && (raw[at] == ' ' || raw[at] == '\n' || raw[at] == '\r' || raw[at] == '\t') {
		at++
	}
	return at
}

// endOf returns the index after the value that starts at start.
func endOf(raw []byte, start int) int {
	depth, isInText := 0, false
	for at := start; at < len(raw); at++ {
		switch c := raw[at]; {
		case isInText:
			if c == '\\' {
				at++
			} else if c == '"' {
				isInText = false
			}
		case c == '"':
			isInText = true
		case c == '{' || c == '[':
			depth++
		case c == '}' || c == ']':
			if depth == 0 {
				return at
			}
			depth--
		case depth == 0 && (c == ',' || c == ' ' || c == '\n' || c == '\r' || c == '\t'):
			return at
		}
	}
	return len(raw)
}

// decoder reads one JSON value that is not null. The form of a value does not tell its type: a float
// can look like an integer.
type decoder func(raw []byte) (any, bool)

func decoderOf(name string) decoder {
	kind, _, _ := strings.Cut(name, " ")
	switch kind {
	case "int", "link":
		return func(raw []byte) (any, bool) {
			v, err := strconv.ParseInt(string(raw), 10, 64)
			return v, err == nil
		}
	case "float":
		return func(raw []byte) (any, bool) {
			v, err := strconv.ParseFloat(string(raw), 64)
			return v, err == nil
		}
	case "decimal", "money":
		return func(raw []byte) (any, bool) {
			v, err := ParseDecimal(string(raw))
			return v, err == nil
		}
	case "bool":
		return func(raw []byte) (any, bool) {
			isTrue := string(raw) == "true"
			return isTrue, isTrue || string(raw) == "false"
		}
	case "string", "choice":
		return func(raw []byte) (any, bool) {
			v, ok := readText(raw)
			return v, ok
		}
	case "date":
		return textAs(func(s string) (any, bool) {
			v, err := ParseDate(s)
			return v, err == nil
		})
	case "timestamp":
		return textAs(func(s string) (any, bool) {
			v, err := time.Parse(time.RFC3339Nano, s)
			return v.UTC(), err == nil
		})
	case "appointment":
		return textAs(func(s string) (any, bool) {
			v, ok := parseAppointment(s)
			return v, ok
		})
	case "file":
		return func(raw []byte) (any, bool) {
			var v FileInfo
			err := json.Unmarshal(raw, &v)
			return v, err == nil && v.Size >= 0
		}
	default:
		return func(raw []byte) (any, bool) { return json.RawMessage(raw), true }
	}
}

func readText(raw []byte) (string, bool) {
	// Most texts have no escape. Then the bytes between the quotes are the text.
	if raw[0] == '"' && bytes.IndexByte(raw, '\\') < 0 {
		return string(raw[1 : len(raw)-1]), true
	}
	var v string
	err := json.Unmarshal(raw, &v)
	return v, err == nil
}

func textAs(read func(string) (any, bool)) decoder {
	return func(raw []byte) (any, bool) {
		s, ok := readText(raw)
		if !ok {
			return nil, false
		}
		return read(s)
	}
}
