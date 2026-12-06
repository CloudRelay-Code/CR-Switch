package externalapi

import (
	"bufio"
	"bytes"
	"errors"
	"fmt"
	"io"
	"net/http"
	"strings"
	"time"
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

func nativeStream(w http.ResponseWriter, resp *http.Response, group string, idle time.Duration, begin time.Time, result callResult) callResult {
	if idle <= 0 {
		idle = 90 * time.Second
	}
	reader := bufio.NewReader(idleReader{body: resp.Body, timeout: idle})
	var terminal, failed bool
	for {
		event, err := readSSE(reader)
		if len(event.wire) > 0 {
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
			obj := rawObject(event.data)
			result.usage.observe(group, obj)
			kind := event.name
			if kind == "" {
				kind = rawString(obj["type"])
			}
			if len(event.data) > 0 && result.outcome.TTFTMS == 0 {
				result.outcome.TTFTMS = max(1, time.Since(begin).Milliseconds())
			}
			terminal = terminal || strings.TrimSpace(string(event.data)) == "[DONE]" || kind == "message_stop" || kind == "response.completed" || kind == "response.incomplete"
			failed = failed || kind == "error" || kind == "response.failed" || (obj != nil && len(obj["error"]) != 0 && string(obj["error"]) != "null")
		}
		if err != nil {
			if terminal && !failed && errors.Is(err, io.EOF) {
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
