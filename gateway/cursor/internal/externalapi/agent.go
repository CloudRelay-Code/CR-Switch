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
	if !business {
		for _, choice := range rawArray(obj["choices"]) {
			if rawString(rawObject(choice["delta"])["reasoning_signature"]) != "" {
				business = true
				break
			}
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
func (t *Turn) Invoke(ctx context.Context, s config.Snapshot, body map[string]json.RawMessage, send func(json.RawMessage) error) error {
	t.mu.Lock()
	defer t.mu.Unlock()
	if t.closed || body == nil || send == nil {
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
	code := "no_eligible_slot"
	err = t.h.router.Run(ctx, plan, safe, func(c config.Candidate) model.Outcome {
		w := &agentSink{header: make(http.Header), send: send}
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
		success = ctx.Err() == nil && result.code == "" && w.done && w.started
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
