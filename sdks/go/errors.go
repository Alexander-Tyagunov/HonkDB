package lobsterdb

import (
	"fmt"
	"log/slog"
	"strconv"
)

// The names in this file can change until the API contract of the server is final.

// Kind tells what a program can do about an [Error]. Compare it with errors.Is:
//
//	if errors.Is(err, lobsterdb.ErrUnknownOutcome) { ... }
type Kind string

// An error has exactly one of these kinds.
const (
	// ErrConfig: an option, the address or the token is not valid.
	ErrConfig Kind = "config"
	// ErrConnection: there is no connection, or it broke.
	ErrConnection Kind = "connection"
	// ErrTimeout: there was no answer in time, or the caller stopped the call.
	ErrTimeout Kind = "timeout"
	// ErrAuth: the server does not accept the token, or its role does not permit the call.
	ErrAuth Kind = "auth"
	// ErrRequest: the client or the server refused the input. Nothing was saved.
	ErrRequest Kind = "request"
	// ErrBusy: the server has no place for the call now.
	ErrBusy Kind = "busy"
	// ErrServer: the server failed.
	ErrServer Kind = "server"
	// ErrProtocol: the answer is not one of a LobsterDB server, is cut, or is too large.
	ErrProtocol Kind = "protocol"
	// ErrUnknownOutcome: a write was sent, but there is no clear answer. It can be saved. Look at
	// the data before you send it again. Such an error matches no other kind, so a program that
	// repeats after ErrTimeout does not repeat a write.
	ErrUnknownOutcome Kind = "unknown outcome"
)

// Error lets a Kind be the target of errors.Is.
func (k Kind) Error() string { return "lobsterdb: " + string(k) }

// ErrParamsNotSupported tells that the server cannot take parameters yet.
var ErrParamsNotSupported error = refuse("the server does not support query parameters yet")

// Error is each error of this package. Its text has the operation, the status, the code and a fixed
// reason of this package. It never has a value, a token, an address or a text of the server.
type Error struct {
	Kind Kind
	// Op is the call, such as "query". It is empty when nothing was sent.
	Op string
	// Status is the HTTP status, or 0 without an answer.
	Status int
	// Code and RequestID are empty until the server sends them.
	Code      string
	RequestID string

	reason string
	// It is behind a pointer, so fmt shows an address when this struct is a part of another one.
	details *serverText
	// Only an error of the context. Other errors can have a part of the answer in their text.
	cause error
}

type serverText struct {
	message, hint string
	start, end    int
	hasPosition   bool
}

func (e *Error) Error() string { return e.summary() }

func (e Error) summary() string {
	text := e.Kind.Error()
	if e.Op != "" {
		text += ": " + e.Op
	}
	if e.Status != 0 {
		text += ": status " + strconv.Itoa(e.Status)
	}
	if e.Code != "" {
		text += ", code " + e.Code
	}
	if e.reason != "" {
		text += ": " + e.reason
	}
	return text
}

// Format hides the text of the server for each verb.
func (e Error) Format(f fmt.State, _ rune) { hidden(f, e.summary()) }

// LogValue hides the text of the server in log/slog.
func (e Error) LogValue() slog.Value { return slog.StringValue(e.summary()) }

// Is compares the kind.
func (e *Error) Is(target error) bool {
	kind, ok := target.(Kind)
	return ok && kind == e.Kind
}

// Unwrap returns [context.Canceled], [context.DeadlineExceeded] or nil.
func (e *Error) Unwrap() error { return e.cause }

// ServerMessage returns the text of the server. It can have values of the database and of the
// request. Do not log it or show it to other persons.
func (e *Error) ServerMessage() string { return e.text().message }

// ServerHint returns how to correct the input. It can have data, as [Error.ServerMessage].
func (e *Error) ServerHint() string { return e.text().hint }

// Position returns the bytes of Query.Text that are wrong. ok is false when the server sent none.
func (e *Error) Position() (start, end int, ok bool) {
	text := e.text()
	return text.start, text.end, text.hasPosition
}

func (e *Error) text() serverText {
	if e.details == nil {
		return serverText{}
	}
	return *e.details
}

func refuse(reason string) *Error       { return &Error{Kind: ErrRequest, reason: reason} }
func refuseConfig(reason string) *Error { return &Error{Kind: ErrConfig, reason: reason} }

func protocolError(op, reason string) *Error {
	return &Error{Kind: ErrProtocol, Op: op, reason: reason}
}

func notLobster(op string) *Error {
	return protocolError(op, "the answer is not one of a LobsterDB server")
}

// unknown makes an error of a write that was sent. It keeps the rest, such as the status.
func unknown(e *Error) *Error {
	e.Kind = ErrUnknownOutcome
	return e
}

// notSent tells that a failed call reached no server, so nothing can be saved.
func notSent(e *Error) *Error {
	e.reason += ", nothing was sent"
	return e
}
