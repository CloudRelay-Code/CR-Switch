package externalapi

import (
	"context"
	"encoding/json"
	"fmt"
	"io"
	"net"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/config"
)

const matrixRequest = `{"model":"public","messages":[{"role":"system","content":"instruction"},{"role":"user","content":[{"type":"text","text":"before"},{"type":"image_url","image_url":{"url":"data:image/png;base64,iVBORw0KGgo="}},{"type":"text","text":"after"}]},{"role":"assistant","content":null,"tool_calls":[{"id":"call_prior","type":"function","function":{"name":"lookup","arguments":"{}"}}]},{"role":"tool","tool_call_id":"call_prior","content":"old_result"}],"tools":[{"type":"function","function":{"name":"lookup","description":"look up","parameters":{"type":"object","properties":{"q":{"type":"string"}}}}}],"tool_choice":{"type":"function","function":{"name":"lookup"}},"temperature":0.2,"max_completion_tokens":32}`

type protocolFixture struct {
	group, path, auth, syncBody string
	frames                      []string
	requestFields               []string
}

var protocolFixtures = []protocolFixture{
	{"chat_completions", "/v1/chat/completions", "Authorization",
		`{"id":"nat","object":"chat.completion","choices":[{"message":{"content":"ok","tool_calls":[{"id":"call_new","type":"function","function":{"name":"lookup","arguments":"{}"}}]},"finish_reason":"tool_calls"}],"usage":{"prompt_tokens":6,"completion_tokens":2},"vendor_extension":"yes"}`,
		[]string{`{"choices":[{"delta":{"content":"ok","tool_calls":[{"index":0,"id":"call_new","function":{"name":"lookup","arguments":"{}"}}]},"finish_reason":"tool_calls"}]}`, `{"choices":[],"usage":{"prompt_tokens":6,"completion_tokens":2}}`, "[DONE]"}, []string{`"messages"`, `"image_url"`, `"tool_choice"`, `"model":"up-model"`}},
	{"responses", "/v1/responses", "Authorization",
		`{"id":"resp_1","status":"completed","output":[{"type":"message","content":[{"type":"output_text","text":"ok"}]},{"type":"function_call","status":"completed","id":"fc_new","call_id":"call_new","name":"lookup","arguments":"{}"}],"usage":{"input_tokens":6,"output_tokens":2,"input_tokens_details":{"cached_tokens":2},"output_tokens_details":{"reasoning_tokens":1}}}`,
		[]string{`{"type":"response.output_text.delta","delta":"ok"}`, `{"type":"response.output_item.added","output_index":2,"item":{"id":"fc_new","type":"function_call","call_id":"call_new","name":"lookup","arguments":""}}`, `{"type":"response.function_call_arguments.delta","output_index":2,"item_id":"fc_new","delta":"{"}`, `{"type":"response.function_call_arguments.delta","output_index":2,"item_id":"fc_new","delta":"}"}`, `{"type":"response.completed","response":{"status":"completed","usage":{"input_tokens":6,"output_tokens":2,"input_tokens_details":{"cached_tokens":2},"output_tokens_details":{"reasoning_tokens":1}}}}`}, []string{`"instructions":"instruction"`, `"input_image"`, `"type":"function_call_output"`, `"call_id":"call_prior"`, `"max_output_tokens":32`, `"tool_choice":{"name":"lookup","type":"function"}`}},
	{"messages", "/v1/messages", "X-Api-Key",
		`{"id":"msg_1","type":"message","content":[{"type":"text","text":"ok"},{"type":"tool_use","id":"call_new","name":"lookup","input":{}}],"stop_reason":"tool_use","usage":{"input_tokens":4,"cache_read_input_tokens":2,"output_tokens":2}}`,
		[]string{`{"type":"message_start","message":{"id":"msg_1","usage":{"input_tokens":4,"cache_read_input_tokens":2,"output_tokens":1}}}`, `{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"ok"}}`, `{"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"call_new","name":"lookup","input":{}}}`, `{"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{}"}}`, `{"type":"content_block_stop","index":1}`, `{"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":2}}`, `{"type":"message_stop"}`}, []string{`"system"`, `"instruction"`, `"media_type":"image/png"`, `"type":"tool_result"`, `"tool_use_id":"call_prior"`, `"max_tokens":32`, `"input_schema"`, `"type":"tool"`}},
	{"gemini_native", "/v1beta/models/up-model:", "X-Goog-Api-Key",
		`{"candidates":[{"content":{"role":"model","parts":[{"text":"ok"},{"functionCall":{"id":"call_new","name":"lookup","args":{}}}]},"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":6,"candidatesTokenCount":1,"thoughtsTokenCount":1,"cachedContentTokenCount":2}}`,
		[]string{`{"candidates":[{"content":{"parts":[{"text":"ok"}]}}]}`, `{"candidates":[{"content":{"parts":[{"functionCall":{"id":"call_new","name":"lookup","args":{}}}]},"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":6,"candidatesTokenCount":1,"thoughtsTokenCount":1,"cachedContentTokenCount":2}}`}, []string{`"systemInstruction"`, `"inlineData"`, `"functionResponse"`, `"id":"call_prior"`, `"maxOutputTokens":32`, `"functionDeclarations"`, `"allowedFunctionNames":["lookup"]`}},
}

func matrixSnap(url string, p protocolFixture) config.Snapshot {
	s := poolSnapshot(url)
	s.Routes[0].Model = "public"
	s.Routes[0].UpstreamModel = "up-model"
	s.Routes[0].Protocol = p.group
	if p.group == "gemini_native" {
		s.Routes[0].BaseURL += "/v1beta"
	}
	return s
}

func TestGatewayChatProtocolMatrix(t *testing.T) {
	for _, p := range protocolFixtures {
		for _, stream := range []bool{false, true} {
			t.Run(fmt.Sprintf("%s/%t", p.group, stream), func(t *testing.T) {
				var calls atomic.Int32
				upstream := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
					calls.Add(1)
					data, _ := io.ReadAll(r.Body)
					wantPath := p.path
					if p.group == "gemini_native" {
						if stream {
							wantPath += "streamGenerateContent"
							if r.URL.Query().Get("alt") != "sse" {
								t.Error("missing Gemini SSE format")
							}
						} else {
							wantPath += "generateContent"
						}
					}
					if r.Method != "POST" || r.URL.Path != wantPath || !strings.HasSuffix(r.Header.Get(p.auth), "secret-a") {
						t.Errorf("HTTP %s %s %v", r.Method, r.URL, r.Header)
					}
					for _, field := range p.requestFields {
						if !strings.Contains(string(data), field) {
							t.Errorf("missing %s in %s", field, data)
						}
					}
					if i, j, k := strings.Index(string(data), "before"), strings.Index(string(data), "iVBORw0KGgo"), strings.Index(string(data), "after"); !(0 <= i && i < j && j < k) {
						t.Errorf("image order %s", data)
					}
					if stream {
						w.Header().Set("Content-Type", "text/event-stream")
						for _, frame := range p.frames {
							fmt.Fprintf(w, "data: %s\n\n", frame)
							w.(http.Flusher).Flush()
						}
					} else {
						w.Header().Set("Content-Type", "application/json")
						io.WriteString(w, p.syncBody)
					}
				}))
				defer upstream.Close()
				snap := matrixSnap(upstream.URL, p)
				var obs Observation
				h := NewHandler(func() config.Snapshot { return snap }, func(o Observation) { obs = o })
				input := matrixRequest
				if stream {
					input = strings.TrimSuffix(input, "}") + `,"stream":true,"stream_options":{"include_usage":true}}`
				}
				response := doExternalRequest(t, h, "POST", "/v1/chat/completions", input, "chat-token")
				output := response.Body.String()
				if response.Code != 200 || calls.Load() != 1 || obs.Result != "succeeded" || !strings.Contains(output, `"call_new"`) || !strings.Contains(output, `"ok"`) {
					t.Fatalf("status %d calls %d observed %s output %s", response.Code, calls.Load(), obs.Result, output)
				}
				if obs.Usage.InputTokens == nil || obs.Usage.OutputTokens == nil {
					t.Fatalf("missing wire usage %+v", obs.Usage)
				}
				if !strings.Contains(output, `"prompt_tokens":6`) || !strings.Contains(output, `"completion_tokens":2`) {
					t.Fatalf("chat usage %s", output)
				}
				if stream {
					if strings.Count(output, "[DONE]") != 1 || !strings.Contains(output, `"index":0`) || !strings.Contains(output, `"choices":[]`) {
						t.Fatalf("stream output %s", output)
					}
					if p.group != "chat_completions" && !strings.Contains(output, `"object":"chat.completion.chunk"`) {
						t.Fatalf("chunk type %s", output)
					}
				} else {
					var body struct {
						Object  string
						Choices []struct {
							Finish  string `json:"finish_reason"`
							Message struct {
								Calls []struct {
									ID       string
									Function struct{ Arguments string }
								} `json:"tool_calls"`
							}
						}
					}
					if json.Unmarshal(response.Body.Bytes(), &body) != nil || body.Object != "chat.completion" || len(body.Choices) != 1 || body.Choices[0].Finish != "tool_calls" || body.Choices[0].Message.Calls[0].Function.Arguments != "{}" {
						t.Fatalf("chat JSON %s", output)
					}
				}
			})
		}
	}
}
func TestGatewayNativePassthrough(t *testing.T) {
	for _, tc := range []struct{ group, path, fields string }{{"chat_completions", "/v1/chat/completions", `"messages":[]`}, {"responses", "/v1/responses", `"input":"hi"`}, {"messages", "/v1/messages", `"messages":[]`}} {
		const upstreamBody = `{"error":{"code":"native_extension","nested":[1,2]},"other":true}`
		u := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
			b, _ := io.ReadAll(r.Body)
			if !strings.Contains(string(b), `"vendor_option":{"x":1}`) {
				t.Errorf("missing extension %s", b)
			}
			w.WriteHeader(422)
			io.WriteString(w, upstreamBody)
		}))
		s := poolSnapshot(u.URL)
		s.Routes[0].Protocol = tc.group
		h := NewHandler(func() config.Snapshot { return s }, nil)
		out := doExternalRequest(t, h, "POST", tc.path, `{"model":"shared","vendor_option":{"x":1},`+tc.fields+"}", "")
		if out.Code != 422 || out.Body.String() != upstreamBody {
			t.Errorf("%s result %d %s", tc.group, out.Code, out.Body.String())
		}
		u.Close()
	}
}

func framesResponse(t *testing.T, group string, frames []string, body string) (*httptest.ResponseRecorder, Observation, int) {
	t.Helper()
	var calls atomic.Int32
	u := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		calls.Add(1)
		w.Header().Set("Content-Type", "text/event-stream")
		for _, frame := range frames {
			fmt.Fprintf(w, "data: %s\n\n", frame)
			w.(http.Flusher).Flush()
		}
	}))
	defer u.Close()
	snap := poolSnapshot(u.URL)
	snap.Routes[0].Protocol = group
	var obs Observation
	h := NewHandler(func() config.Snapshot { return snap }, func(o Observation) { obs = o })
	return doExternalRequest(t, h, "POST", "/v1/chat/completions", body, ""), obs, int(calls.Load())
}

const streamingChat = `{"model":"shared","messages":[{"role":"user","content":"hello"}],"stream":true,"stream_options":{"include_usage":true}}`

func TestGatewayResponsesParallelCallsAndLateUsage(t *testing.T) {
	frames := []string{
		`{"type":"response.reasoning_summary_text.delta","delta":"thinking"}`,
		`{"type":"response.output_item.added","output_index":2,"item":{"id":"fc_a","call_id":"call_a","type":"function_call","name":"one"}}`,
		`{"type":"response.output_item.added","output_index":4,"item":{"id":"fc_b","call_id":"call_b","type":"function_call","name":"two"}}`,
		`{"type":"response.function_call_arguments.delta","output_index":4,"item_id":"fc_b","delta":"{\"b\":"}`,
		`{"type":"response.function_call_arguments.delta","output_index":2,"item_id":"fc_a","delta":"{\"a\":"}`,
		`{"type":"response.function_call_arguments.delta","output_index":2,"item_id":"fc_a","delta":"1}"}`,
		`{"type":"response.function_call_arguments.delta","output_index":4,"item_id":"fc_b","delta":"2}"}`,
		`{"type":"response.completed","response":{"status":"completed","usage":{"input_tokens":9,"output_tokens":4,"input_tokens_details":{"cached_tokens":3},"output_tokens_details":{"reasoning_tokens":2}}}}`,
		`{"type":"response.completed","response":{"status":"completed","usage":{"input_tokens":800,"output_tokens":800}}}`,
	}
	r, obs, calls := framesResponse(t, "responses", frames, streamingChat)
	if calls != 1 || obs.Result != "succeeded" || obs.Usage.InputTokens == nil || *obs.Usage.InputTokens != 6 || *obs.Usage.ReasoningTokens != 2 {
		t.Fatalf("observation %d %+v", calls, obs)
	}
	if !strings.Contains(r.Body.String(), `"reasoning_content":"thinking"`) || !strings.Contains(r.Body.String(), `"prompt_tokens":9`) {
		t.Fatalf("chat output %s", r.Body.String())
	}
	type combined struct{ ID, Args string }
	combinedCalls := map[int]combined{}
	for _, line := range strings.Split(r.Body.String(), "\n") {
		raw, ok := strings.CutPrefix(line, "data: ")
		if !ok || raw == "[DONE]" {
			continue
		}
		var out struct {
			Choices []struct {
				Delta struct {
					Tools []struct {
						ID       string
						Index    int
						Function struct{ Arguments string }
					} `json:"tool_calls"`
				}
			}
		}
		if json.Unmarshal([]byte(raw), &out) != nil {
			t.Fatal(raw)
		}
		for _, choice := range out.Choices {
			for _, tool := range choice.Delta.Tools {
				c := combinedCalls[tool.Index]
				if tool.ID != "" {
					c.ID = tool.ID
				}
				c.Args += tool.Function.Arguments
				combinedCalls[tool.Index] = c
			}
		}
	}
	if combinedCalls[0] != (combined{"call_a", `{"a":1}`}) || combinedCalls[1] != (combined{"call_b", `{"b":2}`}) {
		t.Fatalf("indexed tool deltas %+v", combinedCalls)
	}
}
func TestGatewayConvertedStreamsDetectTruncationAndRefusal(t *testing.T) {
	for _, tc := range []struct {
		group            string
		frames           []string
		result, contains string
		done             bool
	}{
		{"gemini_native", []string{`{"candidates":[{"content":{"parts":[{"text":"partial"}]}}]}`}, "interrupted", "partial", false},
		{"responses", []string{`{"type":"response.reasoning_text.delta","delta":"private thinking"}`, "[DONE]"}, "interrupted", "private thinking", false},
		{"responses", []string{`{"type":"response.output_text.delta","delta":"partial"}`, `{"type":"response.failed","response":{"error":{"message":"sensitive_error"}}}`}, "interrupted", "partial", false},
		{"messages", []string{`{"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"withheld","name":"lookup","input":{}}}`, `{"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{}"}}`, `{"type":"content_block_stop","index":0}`, `{"type":"message_delta","delta":{"stop_reason":"refusal"}}`, `{"type":"message_stop"}`}, "succeeded", `"finish_reason":"content_filter"`, true},
		{"responses", []string{`{"type":"response.output_item.added","item":{"type":"function_call","id":"fc_a","call_id":"call_a","name":"lookup"}}`, `{"type":"response.function_call_arguments.delta","item_id":"fc_a","delta":"{"}`, `{"type":"response.incomplete","response":{"status":"incomplete","incomplete_details":{"reason":"max_output_tokens"}}}`}, "succeeded", `"finish_reason":"length"`, true},
	} {
		r, obs, n := framesResponse(t, tc.group, tc.frames, streamingChat)
		out := r.Body.String()
		if n != 1 || obs.Result != tc.result || !strings.Contains(out, tc.contains) || strings.Contains(out, "[DONE]") != tc.done || strings.Contains(out, "withheld") || strings.Contains(out, "sensitive_error") {
			t.Fatalf("case %s output %s, observation %+v calls %d", tc.group, out, obs, n)
		}
	}
}
func TestGatewayGeminiReportedUsageAndUnknown(t *testing.T) {
	for _, tc := range []struct {
		group   string
		frames  []string
		in, out int64
		known   bool
	}{
		{"gemini_native", []string{`{"candidates":[{"content":{"parts":[{"text":"ok"}]},"finishReason":"STOP"}]}`, `{"usageMetadata":{"promptTokenCount":7,"cachedContentTokenCount":2,"toolUsePromptTokenCount":1,"candidatesTokenCount":3,"thoughtsTokenCount":1,"totalTokenCount":12}}`}, 6, 4, true},
		{"gemini_native", []string{`{"candidates":[{"content":{"parts":[{"text":"ok"}]},"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":0,"candidatesTokenCount":0}}`}, 0, 0, true},
		{"messages", []string{`{"type":"message_delta","delta":{"stop_reason":"end_turn"}}`, `{"type":"message_stop"}`}, 0, 0, false},
	} {
		r, obs, _ := framesResponse(t, tc.group, tc.frames, streamingChat)
		if obs.Result != "succeeded" || (obs.Usage.InputTokens != nil) != tc.known || (obs.Usage.OutputTokens != nil) != tc.known || (tc.known && (*obs.Usage.InputTokens != tc.in || *obs.Usage.OutputTokens != tc.out)) {
			t.Fatalf("usage %s %+v output %s", tc.group, obs.Usage, r.Body.String())
		}
		if strings.Contains(r.Body.String(), `"choices":[]`) != tc.known {
			t.Fatalf("usage presence %s", r.Body.String())
		}
	}
}
func TestGatewayRejectsUnrepresentableParametersBeforeUpstream(t *testing.T) {
	var calls atomic.Int32
	u := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) { calls.Add(1); io.WriteString(w, "{}") }))
	defer u.Close()
	for _, tc := range []struct{ group, body, name string }{
		{"messages", `{"model":"shared","messages":[],"logit_bias":{"10":1}}`, "logit_bias"},
		{"responses", `{"model":"shared","messages":[{"role":"assistant","audio":{"id":"audio_x"}}]}`, "messages.audio"},
		{"gemini_native", `{"model":"shared","messages":[{"role":"user","content":[{"type":"image_url","image_url":{"url":"file:///private/image.png"}}]}]}`, "image_url"},
		{"gemini_native", `{"model":"shared","messages":[{"role":"tool","tool_call_id":"unknown","content":"got it"}]}`, "name"},
	} {
		s := poolSnapshot(u.URL)
		s.Routes[0].Protocol = tc.group
		var obs Observation
		h := NewHandler(func() config.Snapshot { return s }, func(o Observation) { obs = o })
		r := doExternalRequest(t, h, "POST", "/v1/chat/completions", tc.body, "")
		if calls.Load() != 0 || len(obs.Attempts) != 0 || r.Code != 400 || !strings.Contains(r.Body.String(), tc.name) {
			t.Errorf("%s status %d calls %d attempts %d body %s", tc.name, r.Code, calls.Load(), len(obs.Attempts), r.Body.String())
		}
	}
}

func TestGatewayStreamingHeaderIdleAndBusinessTTFT(t *testing.T) {
	var calls atomic.Int32
	u := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		calls.Add(1)
		if strings.Contains(r.Header.Get("Authorization"), "secret-a") {
			select {
			case <-r.Context().Done():
				return
			case <-time.After(100 * time.Millisecond):
			}
		}
		w.Header().Set("Content-Type", "text/event-stream")
		io.WriteString(w, "data: {\"choices\":[{\"delta\":{\"role\":\"assistant\"}}]}\n\n")
		w.(http.Flusher).Flush()
		for range 4 {
			time.Sleep(8 * time.Millisecond)
			io.WriteString(w, ": keepalive\n\n")
			w.(http.Flusher).Flush()
		}
		io.WriteString(w, "data: {\"choices\":[{\"delta\":{\"content\":\"ok\"}}]}\n\ndata: [DONE]\n\n")
	}))
	defer u.Close()
	snap := poolSnapshot(u.URL)
	snap.StreamIdleTimeout = 25 * time.Millisecond
	var observed Observation
	h := NewHandler(func() config.Snapshot { return snap }, func(o Observation) { observed = o })
	r := doExternalRequest(t, h, "POST", "/v1/chat/completions", streamingChat, "")
	if r.Code != 200 || calls.Load() != 2 || len(observed.Attempts) != 2 || observed.Attempts[0].TTFTMS != 0 || observed.Attempts[1].TTFTMS < 30 {
		t.Fatalf("observed %+v calls %d", observed, calls.Load())
	}
}
func TestGatewaySessionHashOnlyForAcknowledgedConversations(t *testing.T) {
	var code atomic.Int32
	code.Store(400)
	u := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.WriteHeader(int(code.Load()))
		io.WriteString(w, `{"id":"resp_id","output":[],"status":"completed"}`)
	}))
	defer u.Close()
	snap := poolSnapshot(u.URL)
	snap.SessionHashKey = []byte("hmac secret")
	snap.Routes[0].Protocol = "responses"
	var records []Observation
	h := NewHandler(func() config.Snapshot { return snap }, func(o Observation) { records = append(records, o) })
	const body = `{"model":"shared","input":"hi","conversation":{"id":"conv_private"}}`
	doExternalRequest(t, h, "POST", "/v1/responses", body, "")
	code.Store(200)
	doExternalRequest(t, h, "POST", "/v1/responses", body, "")
	doExternalRequest(t, h, "POST", "/v1/responses", body, "")
	if len(records) != 3 || records[0].SessionHash != "" || records[1].SessionHash == "" || records[1].SessionHash == "conv_private" || records[1].SessionHash != records[2].SessionHash {
		t.Fatalf("conversation hashes %q %q %q", records[0].SessionHash, records[1].SessionHash, records[2].SessionHash)
	}
}
func TestGatewayGeminiCallsRoundTripWithAndWithoutProviderID(t *testing.T) {
	for _, providerID := range []string{"", "from_provider"} {
		var seen []map[string]json.RawMessage
		u := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
			data, _ := io.ReadAll(r.Body)
			seen = append(seen, rawObject(data))
			if len(seen) == 1 {
				id := ""
				if providerID != "" {
					id = `"id":"from_provider",`
				}
				fmt.Fprintf(w, `{"candidates":[{"content":{"parts":[{"thoughtSignature":"opaque","functionCall":{%s"name":"lookup","args":{"q":1}}}]},"finishReason":"STOP"}]}`, id)
			} else {
				io.WriteString(w, `{"candidates":[{"content":{"parts":[{"text":"result"}]},"finishReason":"STOP"}]}`)
			}
		}))
		s := poolSnapshot(u.URL)
		s.Routes[0].Protocol = "gemini_native"
		h := NewHandler(func() config.Snapshot { return s }, nil)
		r := doExternalRequest(t, h, "POST", "/v1/chat/completions", `{"model":"shared","messages":[{"role":"user","content":"question"}]}`, "")
		var chat struct {
			Choices []struct{ Message map[string]json.RawMessage }
		}
		if json.Unmarshal(r.Body.Bytes(), &chat) != nil || len(chat.Choices) != 1 {
			t.Fatal(r.Body.String())
		}
		message := chat.Choices[0].Message
		tool := rawArray(message["tool_calls"])[0]
		id := rawString(tool["id"])
		if id == "" || (providerID != "" && id != providerID) {
			t.Fatalf("call id %q", id)
		}
		raw, _ := json.Marshal(map[string]any{"model": "shared", "messages": []any{map[string]any{"role": "user", "content": "question"}, message, map[string]any{"role": "tool", "tool_call_id": id, "content": "answer"}}})
		r = doExternalRequest(t, h, "POST", "/v1/chat/completions", string(raw), "")
		if r.Code != 200 || len(seen) != 2 {
			t.Fatalf("round trip %s", r.Body.String())
		}
		wire := string(seen[1]["contents"])
		if !strings.Contains(wire, `"thoughtSignature":"opaque"`) || !strings.Contains(wire, `"functionResponse"`) || !strings.Contains(wire, `"name":"lookup"`) || strings.Contains(wire, "gemini_synth_") || (providerID != "" && strings.Count(wire, `"id":"from_provider"`) != 2) {
			t.Fatal(wire)
		}
		u.Close()
	}
}
func TestGatewayAnthropicCompleteRelayEOF(t *testing.T) {
	for _, tc := range []struct{ group, path string }{{"chat", "/v1/chat/completions"}, {"messages", "/v1/messages"}} {
		for _, closed := range []bool{false, true} {
			u := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
				w.Header().Set("Content-Type", "text/event-stream")
				frames := []string{`{"type":"message_start","message":{"model":"up"}}`, `{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}`, `{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"partial"}}`}
				if closed {
					frames = append(frames, `{"type":"content_block_stop","index":0}`)
				}
				frames = append(frames, `{"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":2}}`)
				for _, f := range frames {
					fmt.Fprintf(w, "data: %s\n\n", f)
				}
			}))
			snap := poolSnapshot(u.URL)
			snap.Routes[0].Protocol = "messages"
			var obs Observation
			h := NewHandler(func() config.Snapshot { return snap }, func(o Observation) { obs = o })
			r := doExternalRequest(t, h, "POST", tc.path, `{"model":"shared","stream":true,"messages":[]}`, "")
			if (obs.Result == "succeeded") != closed || obs.Decision.AttemptCount != 1 || (tc.group == "chat" && strings.Contains(r.Body.String(), "[DONE]") != closed) {
				t.Errorf("closed %t %s output %s result %s", closed, tc.group, r.Body.String(), obs.Result)
			}
			u.Close()
		}
	}
}

func TestGatewayResponsesReasoningAndDeveloperRoundTrip(t *testing.T) {
	var received [][]byte
	u := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		data, _ := io.ReadAll(r.Body)
		received = append(received, data)
		io.WriteString(w, `{"status":"completed","output":[{"id":"rs_1","type":"reasoning","status":"completed","summary":[{"type":"summary_text","text":"think"}],"encrypted_content":"signed-reasoning"},{"type":"message","content":[{"type":"output_text","text":"answer"}]}]}`)
	}))
	defer u.Close()
	s := poolSnapshot(u.URL)
	s.Routes[0].Protocol = "responses"
	h := NewHandler(func() config.Snapshot { return s }, nil)
	r := doExternalRequest(t, h, "POST", "/v1/chat/completions", `{"model":"shared","messages":[{"role":"system","content":"system rules"},{"role":"developer","content":"developer rules"},{"role":"user","content":"question"}]}`, "")
	var chat struct {
		Choices []struct{ Message map[string]any }
	}
	if json.Unmarshal(r.Body.Bytes(), &chat) != nil || len(chat.Choices) != 1 {
		t.Fatal(r.Body.String())
	}
	raw, _ := json.Marshal(map[string]any{"model": "shared", "messages": []any{chat.Choices[0].Message, map[string]any{"role": "user", "content": "next"}}})
	r = doExternalRequest(t, h, "POST", "/v1/chat/completions", string(raw), "")
	if r.Code != 200 || len(received) != 2 || !strings.Contains(string(received[0]), `"role":"developer"`) || !strings.Contains(string(received[1]), `"encrypted_content":"signed-reasoning"`) || !strings.Contains(string(received[1]), `"id":"rs_1"`) {
		t.Fatalf("first %s second %s; status %d", received[0], received[len(received)-1], r.Code)
	}
}
func TestGatewayNativeNonstreamUsageIsNotATTFTEstimate(t *testing.T) {
	u := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		time.Sleep(5 * time.Millisecond)
		io.WriteString(w, `{"choices":[{"message":{"content":"ok"}}],"usage":{"prompt_tokens":7,"prompt_tokens_details":{"cached_tokens":2},"completion_tokens":3}}`)
	}))
	defer u.Close()
	s := poolSnapshot(u.URL)
	var obs Observation
	h := NewHandler(func() config.Snapshot { return s }, func(o Observation) { obs = o })
	doExternalRequest(t, h, "POST", "/v1/chat/completions", `{"model":"shared","messages":[]}`, "")
	if obs.Attempts[0].TTFTMS != 0 || obs.DurationMS < 5 || *obs.Usage.InputTokens != 5 || *obs.Usage.CacheReadTokens != 2 {
		t.Fatalf("native observation %+v", obs)
	}
}

func TestGatewayNativeSSEPreservesProviderExtensions(t *testing.T) {
	for _, tc := range []struct{ group, path, body, wire string }{
		{"responses", "/v1/responses", `{"model":"shared","input":"public input","stream":true,"store":false,"custom":{"value":17}}`, "event: response.output_text.delta\r\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\"ok\",\"custom\":9}\r\n\r\nevent: response.completed\r\ndata: {\"type\":\"response.completed\",\"response\":{\"usage\":{\"input_tokens\":8,\"output_tokens\":2,\"input_tokens_details\":{\"cached_tokens\":2}}}}\r\n\r\n"},
		{"messages", "/v1/messages", `{"model":"shared","messages":[],"stream":true,"custom":{"value":17}}`, "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":6}},\"custom\":9}\n\nevent: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":2}}\n\nevent: message_stop\ndata: {\"type\":\"message_stop\"}\n\n"},
	} {
		u := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
			b, _ := io.ReadAll(r.Body)
			if !strings.Contains(string(b), `"custom":{"value":17}`) {
				t.Error(string(b))
			}
			w.Header().Set("Content-Type", "text/event-stream")
			w.WriteHeader(202)
			io.WriteString(w, tc.wire)
		}))
		s := poolSnapshot(u.URL)
		s.Routes[0].Protocol = tc.group
		var obs Observation
		h := NewHandler(func() config.Snapshot { return s }, func(o Observation) { obs = o })
		r := doExternalRequest(t, h, "POST", tc.path, tc.body, "")
		if r.Code != 202 || r.Body.String() != tc.wire || obs.Result != "succeeded" || *obs.Usage.InputTokens != 6 || *obs.Usage.OutputTokens != 2 {
			t.Fatalf("%s status %d, usage %+v, body %q", tc.group, r.Code, obs.Usage, r.Body.String())
		}
		u.Close()
	}
}
func TestGatewayNeverSendsProviderCredentialsAcrossRedirect(t *testing.T) {
	var redirected atomic.Int32
	foreign := httptest.NewServer(http.HandlerFunc(func(http.ResponseWriter, *http.Request) { redirected.Add(1) }))
	defer foreign.Close()
	origin := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) { http.Redirect(w, r, foreign.URL, 307) }))
	defer origin.Close()
	s := poolSnapshot(origin.URL)
	h := NewHandler(func() config.Snapshot { return s }, nil)
	out := doExternalRequest(t, h, "POST", "/v1/chat/completions", `{"model":"shared","messages":[]}`, "")
	if out.Code != 307 || redirected.Load() != 0 {
		t.Fatalf("status %d redirected calls %d", out.Code, redirected.Load())
	}
}

func TestGatewayProviderToolSchemasAndOfficialResponsesTerminal(t *testing.T) {
	for _, tc := range []struct {
		group, base, model              string
		strict, allowDone, stripPattern bool
	}{
		{"responses", "api.openai.com", "gpt-test", true, false, false}, {"responses", "gateway.invalid", "grok-test", true, true, true}, {"gemini_native", "gateway.invalid", "gemini-test", false, false, true},
	} {
		t.Run(tc.group+"/"+tc.base, func(t *testing.T) {
			var reqBody []byte
			u := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
				reqBody, _ = io.ReadAll(r.Body)
				w.Header().Set("Content-Type", "text/event-stream")
				if tc.group == "responses" {
					io.WriteString(w, "data: {\"type\":\"response.output_text.delta\",\"delta\":\"ok\"}\n\ndata: [DONE]\n\n")
				} else {
					io.WriteString(w, "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"ok\"}]},\"finishReason\":\"STOP\"}]}\n\n")
				}
			}))
			defer u.Close()
			s := poolSnapshot("http://" + tc.base)
			s.Routes[0].Protocol = tc.group
			s.Routes[0].UpstreamModel = tc.model
			var obs Observation
			h := NewHandler(func() config.Snapshot { return s }, func(o Observation) { obs = o })
			h.client.Transport = &http.Transport{DialContext: func(ctx context.Context, network, address string) (net.Conn, error) {
				return (&net.Dialer{}).DialContext(ctx, network, u.Listener.Addr().String())
			}}
			body := `{"model":"shared","messages":[],"stream":true,"tools":[{"type":"function","function":{"name":"lookup","strict":true,"parameters":{"type":"object","properties":{"q":{"type":"string","pattern":"abc"}}}}}]}`
			r := doExternalRequest(t, h, "POST", "/v1/chat/completions", body, "")
			if tc.strict && (!strings.Contains(string(reqBody), `"additionalProperties":false`) || !strings.Contains(string(reqBody), `"required":["q"]`)) {
				t.Errorf("strict schema %s", reqBody)
			}
			if tc.stripPattern && (strings.Contains(string(reqBody), `"pattern":"abc"`) || !strings.Contains(string(reqBody), "schema-constraint")) {
				t.Errorf("provider schema constraints %s", reqBody)
			}
			if tc.group == "responses" && ((obs.Result == "succeeded") != tc.allowDone || strings.Contains(r.Body.String(), "[DONE]") != tc.allowDone) {
				t.Errorf("terminal %s %s", obs.Result, r.Body.String())
			}
		})
	}
}
