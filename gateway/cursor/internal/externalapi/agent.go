package externalapi

import (
	"bufio"
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"io"
	"maps"
	"net/http"
	"sync"
	"time"

	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/config"
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/model"
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/routing"
	"github.com/google/uuid"
)

// agentSink consumes the complete SSE events emitted by nativeStream and
// convertedStream. HTTP headers, role-only deltas and heartbeats are local.
type agentSink struct {
	header                  http.Header
	send                    func(json.RawMessage) error
	started, done, toolSeen bool
	finish                  string
	refused                 bool
}

func (w *agentSink) Header() http.Header { return w.header }
func (w *agentSink) WriteHeader(int)     {}

func (w *agentSink) Write(p []byte) (int, error) {
	if len(p) > maxSSEEventSize {
		return 0, errors.New("event_too_large")
	}
	ev, err := readSSE(bufio.NewReader(bytes.NewReader(p)))
	if err != nil && !errors.Is(err, io.EOF) {
		return 0, err
	}
	if bytes.Equal(bytes.TrimSpace(ev.data), []byte("[DONE]")) {
		w.done = true
		return len(p), nil
	}
	obj := rawObject(ev.data)
	// Provider signatures may be emitted in a standalone delta. The
	// originating slot owns them just as it owns prior reasoning text.
	business := nativeBusinessEvent("chat_completions", ev.name, obj)
	for _, choice := range rawArray(obj["choices"]) {
		delta := rawObject(choice["delta"])
		business = business || rawString(delta["reasoning_signature"]) != ""
		w.refused = w.refused || rawString(delta["refusal"]) != ""
		w.toolSeen = w.toolSeen || len(rawArray(delta["tool_calls"])) != 0
		reason := rawString(choice["finish_reason"])
		if w.finish != "" && (business || reason != "") {
			return 0, errors.New("after_terminal")
		}
		if reason != "" {
			w.finish = reason
		}
	}
	if business {
		w.started = true
		if err := w.send(bytes.Clone(ev.data)); err != nil {
			return 0, err
		}
	}
	return len(p), nil
}

// The final reason may be an otherwise empty delta. A complete JSON payload
// alone does not authorize execution after truncation, refusal or filtering.
func (w *agentSink) complete() bool {
	return w.done && w.started && (!w.toolSeen || w.finish == "tool_calls" && !w.refused)
}

// Some endpoints respond to a streaming request with an ordinary 200 JSON
// error. Treating it as a dropped connection would replay parameter errors.
func agentJSON(w http.ResponseWriter, ev sseEvent, group string, result *callResult) bool {
	if _, agent := w.(*agentSink); !agent || len(ev.data) != 0 || !bytes.HasPrefix(bytes.TrimSpace(ev.wire), []byte("{")) {
		return false
	}
	obj := rawObject(ev.wire)
	result.usage.observe(group, obj)
	if status, failed := providerEnvelopeFailure(obj, ""); failed {
		result.failEnvelope(status)
	} else {
		result.code = "invalid_upstream_response"
	}
	return true
}

// A Responses terminal can revoke a tool that was already projected as
// partial Chat deltas. Reject the whole batch before returning it to Cursor.
func (w *agentSink) observeResponse(name string, obj map[string]json.RawMessage) {
	if t := rawString(obj["type"]); t != "" {
		name = t
	}
	check := func(item map[string]json.RawMessage) {
		if rawString(item["type"]) == "function_call" {
			w.toolSeen = true
			if status := rawString(item["status"]); status != "" && status != "completed" {
				w.refused = true
			}
		}
	}
	switch name {
	case "response.output_item.done":
		check(rawObject(obj["item"]))
	case "response.completed", "response.incomplete":
		r := rawObject(obj["response"])
		if status := rawString(r["status"]); name != "response.completed" || status != "" && status != "completed" {
			w.refused = true
		}
		for _, item := range rawArray(r["output"]) {
			check(item)
		}
	}
}

// Invocation keeps both boundaries inside the router's attempt. Confirm runs
// after admission to the slot. Finish validates the entire batch before the
// attempt can be observed as successful or pinned for a continuation.
type Invocation struct {
	Confirm func(turn, candidate string) bool
	Send    func(json.RawMessage) error
	Finish  func() error
}

// Turn holds only a per-turn ID, routing scope and the last usage. The
// controller must re-authorize the provider credentials for every invocation.
type Turn struct {
	mu                  sync.Mutex
	h                   *Handler
	channel, locked, id string
	usage               Usage
	closed              bool
}

func NewTurn(h *Handler, channel string) *Turn {
	return &Turn{h: h, channel: channel, id: uuid.NewString()}
}
func (t *Turn) Scope() (string, string) {
	t.mu.Lock()
	defer t.mu.Unlock()
	return t.id, t.locked
}
func (t *Turn) Invoke(ctx context.Context, s config.Snapshot, body map[string]json.RawMessage, stream Invocation) error {
	t.mu.Lock()
	defer t.mu.Unlock()
	if t.closed || body == nil || stream.Send == nil || stream.Confirm == nil || stream.Finish == nil {
		return errors.New("invalid_invocation")
	}
	t.usage = Usage{}
	body = maps.Clone(body)
	body["model"] = json.RawMessage(`"agent"`)
	body["stream"] = json.RawMessage("true")
	body["stream_options"] = json.RawMessage(`{"include_usage":true}`)
	id := uuid.NewString()
	started := time.Now()
	record := Observation{RequestID: id, SessionHash: t.id, TimestampUnixMS: started.UnixMilli(),
		Result: "failed", ErrorCode: "no_eligible_slot", Attempts: []Attempt{}}
	defer func() {
		record.DurationMS = time.Since(started).Milliseconds()
		if ctx.Err() != nil {
			record.Result, record.ErrorCode = "canceled", "canceled"
		}
		t.usage = record.Usage
		t.closed = record.Result != "succeeded"
		if t.h.observe != nil {
			t.h.observe(record)
		}
	}()
	q := routing.Request{RequestHash: id, Requirements: requestRequirements(body)}
	plan := t.h.router.AgentPlan(s, q, t.channel, t.locked)
	safe := t.locked == "" && model.ReplaySafe("chat", body)
	req, err := http.NewRequestWithContext(ctx, "POST", "http://localhost/v1/chat/completions", nil)
	if err != nil {
		return err
	}
	success := false
	var validationErr error
	code := "no_eligible_slot"
	err = t.h.router.Run(ctx, plan, safe, func(c config.Candidate) model.Outcome {
		if !stream.Confirm(t.id, c.ID()) || ctx.Err() != nil {
			code = "grant_denied"
			record.ErrorCode = code
			return model.Outcome{}
		}
		w := &agentSink{header: make(http.Header), send: stream.Send}
		w.header.Set("X-Request-ID", id)
		begin := time.Now()
		result := t.h.attempt(w, req, protocolChat, true, body, c, s.StreamIdleTimeout, begin)
		o := result.outcome
		// Buffered tool/think fragments can precede their projected chat
		// delta. Keep the slot pinned even if conversion later fails.
		emitted := w.started || w.toolSeen || o.TTFTMS > 0
		o.Committed = emitted || t.locked != ""
		if emitted {
			t.locked = c.ID()
		}
		success = ctx.Err() == nil && result.code == "" && w.complete()
		if success {
			validationErr = stream.Finish()
			success = validationErr == nil
		}
		code = result.code
		if !success && code == "" {
			code = "invalid_stream"
		}
		o.Success = success
		record.Result = "failed"
		switch {
		case ctx.Err() != nil:
			record.Result, code = "canceled", "canceled"
		case success:
			record.Result = "succeeded"
		case o.Committed:
			record.Result = "interrupted"
		}
		record.ErrorCode = code
		record.Usage = result.usage.accounting(c.Route.Group())
		if o.Attempted {
			record.Attempts = append(record.Attempts, Attempt{ProviderID: c.Route.ID, SlotID: c.Slot.ID,
				Result: record.Result, ErrorCode: code, Status: o.Status, Usage: record.Usage,
				DurationMS: time.Since(begin).Milliseconds(), TTFTMS: o.TTFTMS})
		}
		return o
	})
	if err != nil {
		return err
	}
	if validationErr != nil {
		return validationErr
	}
	if !success {
		return errors.New(code)
	}
	return nil
}

func (t *Turn) Usage() Usage {
	t.mu.Lock()
	defer t.mu.Unlock()
	return t.usage
}
