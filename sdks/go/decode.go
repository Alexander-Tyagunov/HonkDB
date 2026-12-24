package lobsterdb

import (
	"bytes"
	"encoding/json"
	"strconv"
	"strings"
	"time"
)

func decodeResult(body []byte) (*Result, error) {
	var answer struct {
		Columns []string            `json:"columns"`
		Types   []string            `json:"types"`
		Rows    [][]json.RawMessage `json:"rows"`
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
	stats := answer.Stats
	if stats == nil || stats.Truncated == nil || answer.Rows == nil ||
		len(answer.Columns) != len(answer.Types) || stats.Rows != int64(len(answer.Rows)) {
		return nil, notLobster("query")
	}
	width := len(answer.Columns)
	read := make([]decoder, width)
	for i, name := range answer.Types {
		read[i] = decoderOf(name)
	}
	rows := make([][]any, len(answer.Rows))
	for r, row := range answer.Rows {
		if len(row) != width {
			return nil, notLobster("query")
		}
		rows[r] = make([]any, width)
		for i, raw := range row {
			if string(raw) == "null" {
				continue
			}
			value, ok := read[i](raw)
			if !ok {
				return nil, protocolError("query", "a value does not have the type of its column")
			}
			rows[r][i] = value
		}
	}
	return &Result{answer.Columns, answer.Types, rows, Stats{
		stats.Plan, stats.Rows, stats.Scanned, *stats.Truncated,
		time.Duration(stats.Elapsed) * time.Microsecond,
	}}, nil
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
