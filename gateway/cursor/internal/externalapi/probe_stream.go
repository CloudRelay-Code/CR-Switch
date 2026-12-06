package externalapi

import (
	"bufio"
	"bytes"
	"errors"
	"io"
	"net/http"
	"time"
)

// ReadProbeStream observes the same provider protocol projection as gateway chat.
// Bodies, text and upstream errors never enter a probe result.
func ReadProbeStream(resp *http.Response, group, baseURL string, timeout time.Duration, mark func(string)) (Usage, error) {
	if group == "chat_completions" {
		reader := bufio.NewReader(resp.Body)
		var usage Usage
		var finished bool
		for {
			event, err := readSSE(reader)
			data := bytes.TrimSpace(event.data)
			if bytes.Equal(data, []byte("[DONE]")) {
				return usage, nil
			}
			if len(data) != 0 {
				obj := rawObject(data)
				if obj == nil || (len(obj["error"]) != 0 && string(obj["error"]) != "null") || event.name == "error" {
					return Usage{}, errors.New("invalid provider stream")
				}
				usage.observe(group, obj)
				for _, choice := range rawArray(obj["choices"]) {
					delta := rawObject(choice["delta"])
					text := rawString(delta["content"])
					if text == "" {
						text = rawString(delta["refusal"])
					}
					if text != "" || rawString(delta["reasoning_content"]) != "" || len(rawArray(delta["tool_calls"])) > 0 {
						mark(text)
					}
					finished = finished || rawString(choice["finish_reason"]) != ""
				}
			}
			if err != nil {
				if finished && errors.Is(err, io.EOF) {
					return usage, nil
				}
				return Usage{}, errors.New("stream interrupted")
			}
		}
	}
	writer := &probeWriter{headers: make(http.Header), mark: mark}
	result := convertedStream(writer, resp, group, baseURL, timeout, time.Now(), chatIdentity{}, false, callResult{code: "stream_interrupted"})
	if result.code != "" {
		return Usage{}, errors.New("stream interrupted")
	}
	return result.usage.accounting(group), nil
}

type probeWriter struct {
	headers http.Header
	mark    func(string)
}

func (w *probeWriter) Header() http.Header { return w.headers }
func (w *probeWriter) WriteHeader(int)     {}
func (w *probeWriter) Write(data []byte) (int, error) {
	obj := rawObject(bytes.TrimSpace(bytes.TrimPrefix(data, []byte("data:"))))
	for _, choice := range rawArray(obj["choices"]) {
		delta := rawObject(choice["delta"])
		text := rawString(delta["content"])
		if text == "" {
			text = rawString(delta["refusal"])
		}
		if text != "" || rawString(delta["reasoning_content"]) != "" || len(rawArray(delta["tool_calls"])) > 0 {
			w.mark(text)
		}
	}
	return len(data), nil
}
