package externalapi

import (
	"bufio"
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"strings"
	"time"

	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/config"
)

const maxSSEEventSize = 8 << 20

type idleReader struct {
	body    io.ReadCloser
	timeout time.Duration
}

func (r idleReader) Read(dst []byte) (int, error) {
	data, err := readWithIdle(r.body, dst, r.timeout)
	return len(data), err
}

type sseEvent struct {
	wire []byte
	name string
	data []byte
}

func readSSE(reader *bufio.Reader) (sseEvent, error) {
	var event sseEvent
	var line []byte
	for {
		part, err := reader.ReadSlice('\n')
		if len(event.wire)+len(part) > maxSSEEventSize {
			return sseEvent{}, errors.New("upstream event too large")
		}
		event.wire = append(event.wire, part...)
		line = append(line, part...)
		if errors.Is(err, bufio.ErrBufferFull) {
			continue
		}
		trimmed := bytes.TrimSuffix(bytes.TrimSuffix(line, []byte("\n")), []byte("\r"))
		if len(trimmed) == 0 {
			return event, err
		}
		field, value, _ := bytes.Cut(trimmed, []byte(":"))
		value = bytes.TrimPrefix(value, []byte(" "))
		switch string(field) {
		case "event":
			event.name = string(value)
		case "data":
			if event.data != nil {
				event.data = append(event.data, '\n')
			}
			event.data = append(event.data, value...)
		}
		line = line[:0]
		if err != nil {
			return event, err
		}
	}
}

func nativeStream(w http.ResponseWriter, resp *http.Response, group string, idle time.Duration, begin time.Time, result callResult, slots []config.Slot) callResult {
	if idle <= 0 {
		idle = 90 * time.Second
	}
	reader := bufio.NewReader(idleReader{body: resp.Body, timeout: idle})
	var messagesBoundary anthropicBoundary
	for {
		event, err := readSSE(reader)
		if agentJSON(w, event, group, &result) {
			return result
		}
		if len(event.wire) > 0 {
			obj := rawObject(event.data)
			kind := event.name
			if kind == "" {
				kind = rawString(obj["type"])
			}
			result.usage.observe(group, obj)
			if status, failed := providerEnvelopeFailure(obj, kind); failed {
				result.failEnvelope(status)
				wire := redactCredentials(event.wire, slots)
				if !result.outcome.Committed {
					result.status = resp.StatusCode
					result.headers = resp.Header
					result.body = wire
				} else {
					if _, err := w.Write(wire); err != nil {
						result.code = "client_write_failed"
					}
					if f, ok := w.(http.Flusher); ok {
						f.Flush()
					}
				}
				return result
			}
			if !result.outcome.Committed {
				copyResponseHeaders(w.Header(), resp.Header)
				w.WriteHeader(resp.StatusCode)
				result.outcome.Committed = true
			}
			if _, writeErr := w.Write(event.wire); writeErr != nil {
				result.code = "client_write_failed"
				return result
			}
			if f, ok := w.(http.Flusher); ok {
				f.Flush()
			}
			if group == "messages" {
				messagesBoundary.observe(kind, obj)
			}
			if result.outcome.TTFTMS == 0 && nativeBusinessEvent(group, kind, obj) {
				result.outcome.TTFTMS = max(1, time.Since(begin).Milliseconds())
			}
			if strings.TrimSpace(string(event.data)) == "[DONE]" || kind == "message_stop" || kind == "response.completed" || kind == "response.incomplete" {
				result.code = ""
				return result
			}
		}
		if err != nil {
			if messagesBoundary.complete() && errors.Is(err, io.EOF) {
				result.code = ""
			} else {
				result.code = "stream_interrupted"
				result.outcome.TransportFailure = true
			}
			return result
		}
	}
}
func readWithIdle(body io.ReadCloser, buffer []byte, idle time.Duration) ([]byte, error) {
	type result struct {
		data []byte
		err  error
	}
	resultCh := make(chan result, 1)
	go func() {
		n, err := body.Read(buffer)
		resultCh <- result{data: buffer[:n], err: err}
	}()
	timer := time.NewTimer(idle)
	defer timer.Stop()
	select {
	case value := <-resultCh:
		return value.data, value.err
	case <-timer.C:
		_ = body.Close()
		return nil, fmt.Errorf("上游流空闲超过 %s", idle)
	}
}

func nativeBusinessEvent(group, kind string, obj map[string]json.RawMessage) bool {
	switch group {
	case "messages":
		block := rawObject(obj["content_block"])
		delta := rawObject(obj["delta"])
		return rawString(block["type"]) == "tool_use" || rawString(block["text"]) != "" || rawString(block["thinking"]) != "" || rawString(delta["text"]) != "" || rawString(delta["thinking"]) != "" || rawString(delta["partial_json"]) != ""
	case "responses":
		switch kind {
		case "response.output_text.delta", "response.reasoning_text.delta", "response.reasoning_summary_text.delta", "response.function_call_arguments.delta", "response.refusal.delta":
			return rawString(obj["delta"]) != ""
		case "response.output_item.added":
			return rawString(rawObject(obj["item"])["type"]) == "function_call"
		}
	default:
		for _, choice := range rawArray(obj["choices"]) {
			delta := rawObject(choice["delta"])
			if rawString(delta["content"]) != "" || rawString(delta["reasoning_content"]) != "" || rawString(delta["refusal"]) != "" || len(rawArray(delta["tool_calls"])) > 0 {
				return true
			}
		}
	}
	return false
}

type anthropicBoundary struct {
	started, terminalDelta bool
	open                   map[int]bool
}

func (b *anthropicBoundary) observe(kind string, obj map[string]json.RawMessage) {
	switch kind {
	case "message_start":
		b.started = true
	case "content_block_start":
		if b.open == nil {
			b.open = map[int]bool{}
		}
		b.open[indexOf(obj["index"])] = true
	case "content_block_stop":
		delete(b.open, indexOf(obj["index"]))
	case "message_delta":
		b.terminalDelta = rawString(rawObject(obj["delta"])["stop_reason"]) != ""
	}
}
func (b anthropicBoundary) complete() bool { return b.started && b.terminalDelta && len(b.open) == 0 }
