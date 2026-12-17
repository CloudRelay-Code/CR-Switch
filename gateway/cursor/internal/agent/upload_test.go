package agent

import (
	"bytes"
	"context"
	"encoding/hex"
	"errors"
	"net/http"
	"net/http/httptest"
	"testing"
	"time"

	"connectrpc.com/connect"
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/agent/wire/ai"
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/agent/wire/av"
	"google.golang.org/protobuf/proto"
)

func TestUpload(t *testing.T) {
	for _, c := range []struct {
		hex string
		bin []byte
		ok  bool
	}{
		{"61", nil, true}, {"", []byte("a"), true}, {"61", []byte("a"), true}, {"62", []byte("a"), false}, {"zz", nil, false}, {"", nil, false},
	} {
		b, err := payload(c.hex, c.bin)
		if (err == nil) != c.ok || c.ok && string(b) != "a" {
			t.Fatal("invalid BidiAppend payload")
		}
	}
}

func TestOrderedUpload(t *testing.T) {
	q := new(uploadQueue)
	for _, n := range []int64{2, 0, 0, 1, 2} {
		if err := q.append(n, []byte{byte(n)}); err != nil {
			t.Fatal(err)
		}
	}
	if !bytes.Equal(bytes.Join(q.ready, nil), []byte{0, 1, 2}) {
		t.Fatal("wrong sequence")
	}
	if q.append(70, []byte{70}) == nil || q.append(-1, []byte{1}) == nil || q.append(3, nil) == nil {
		t.Fatal("unbounded gap or bad frame")
	}
	if q.append(4, []byte{1}) != nil || q.append(4, []byte{2}) == nil {
		t.Fatal("pending conflict")
	}
}

func appendFrame(t *testing.T, ctx context.Context, server *httptest.Server, id *ai.BidiRequestId, n int64, msg proto.Message) error {
	t.Helper()
	raw, err := proto.Marshal(msg)
	if err != nil {
		t.Fatal(err)
	}
	req := &ai.BidiAppendRequest{RequestId: id, AppendSeqno: n, DataBinary: raw}
	if n%2 != 0 {
		req.Data = hex.EncodeToString(raw)
		req.DataBinary = nil
	}
	client := connect.NewClient[ai.BidiAppendRequest, ai.BidiAppendResponse](server.Client(), server.URL+"/aiserver.v1.BidiService/BidiAppend")
	_, err = client.CallUnary(ctx, connect.NewRequest(req))
	return err
}

type acceptSSE struct {
	t     *testing.T
	inner http.RoundTripper
}

func (a acceptSSE) RoundTrip(r *http.Request) (*http.Response, error) {
	response, err := a.inner.RoundTrip(r)
	if err != nil {
		return nil, err
	}
	if response.ProtoMajor != 1 || response.Header.Get("Content-Type") != "text/event-stream" || response.Header.Get("Cache-Control") != "no-cache" || response.Header.Get("X-Cursor-Agent-Transport-Mode") != "http1_sse" {
		a.t.Error("legacy HTTP/1.1 headers missing")
	}
	// Cursor expects a legacy SSE header over a Connect-framed body. Restore
	// the standard MIME type to test the body with the stock Connect client.
	response.Header.Set("Content-Type", "application/connect+proto")
	return response, nil
}

func TestTransportSplitBothFamilies(t *testing.T) {
	for _, family := range []string{"inference", "classic"} {
		for _, mode := range []string{"Poll", "SSE"} {
			t.Run(family+mode, func(t *testing.T) {
				s, f := testService(t, nil)
				ctx, server := localRPC(t, s, false)
				id := &ai.BidiRequestId{RequestId: "split"}
				path := "/aiserver.v1.InferenceService/RunInference"
				inputs := []proto.Message{nativeFirst("A"), nativeInvoke("one", nativeQuestion()), nativeFinish()}
				if family == "classic" {
					path = "/agent.v1.AgentService/Run"
					inputs = []proto.Message{&av.Client{PrewarmRequest: &av.Empty{}}, &av.Client{ClientHeartbeat: &av.Empty{}}, classicRun("classic-split")}
				}
				for _, n := range []int64{2, 0, 0, 1, 2} {
					if err := appendFrame(t, ctx, server, id, n, inputs[n]); err != nil {
						t.Fatal(err)
					}
				}
				if f.count.Load() != 0 {
					t.Fatal("upload alone caused inference")
				}
				url := server.URL + path + mode
				var text string
				var ends int
				add := func(msg proto.Message) {
					switch m := msg.(type) {
					case *av.Server:
						u := m.GetInteractionUpdate()
						text += u.GetTextDelta().GetText()
						if u.GetTurnEnded() != nil {
							ends++
						}
					case *inferenceOutput:
						text += m.GetInvocationResponse().GetResponse().GetTextPart().GetText()
						if e := m.GetInvocationEnd(); e != nil && e.Error == nil {
							ends++
						}
					}
				}
				if mode == "SSE" {
					client := &http.Client{Transport: acceptSSE{t, server.Client().Transport}}
					if family == "inference" {
						stream, err := connect.NewClient[ai.BidiRequestId, inferenceOutput](client, url).CallServerStream(ctx, connect.NewRequest(id))
						if err != nil {
							t.Fatal(err)
						}
						defer stream.Close()
						for stream.Receive() {
							add(stream.Msg())
						}
						if stream.Err() != nil {
							t.Fatal(stream.Err())
						}
					} else {
						stream, err := connect.NewClient[ai.BidiRequestId, av.Server](client, url).CallServerStream(ctx, connect.NewRequest(id))
						if err != nil {
							t.Fatal(err)
						}
						defer stream.Close()
						for stream.Receive() {
							add(stream.Msg())
						}
						if stream.Err() != nil {
							t.Fatal(stream.Err())
						}
					}
				} else {
					c := connect.NewClient[ai.BidiPollRequest, ai.BidiPollResponse](server.Client(), url)
					var seq int64
					var eof bool
					for !eof {
						stream, err := c.CallServerStream(ctx, connect.NewRequest(&ai.BidiPollRequest{RequestId: id}))
						if err != nil {
							t.Fatal(err)
						}
						for stream.Receive() {
							m := stream.Msg()
							if m.Seqno != seq || eof {
								t.Fatal("non-monotonic poll output")
							}
							seq++
							if m.GetEof() {
								eof = true
								continue
							}
							raw, err := hex.DecodeString(m.Data)
							if err != nil {
								t.Fatal(err)
							}
							var response proto.Message = new(inferenceOutput)
							if family == "classic" {
								response = new(av.Server)
							}
							if proto.Unmarshal(raw, response) != nil {
								t.Fatal("invalid poll body")
							}
							add(response)
						}
						stream.Close()
						if stream.Err() != nil {
							t.Fatal(stream.Err())
						}
					}
				}
				if text != "one two" || ends != 1 || f.count.Load() != 1 {
					t.Fatalf("incomplete split response ends=%d", ends)
				}
				if err := appendFrame(t, ctx, server, id, 0, inputs[0]); err == nil {
					t.Fatal("finished request_id was reused")
				}
			})
		}
	}
}

func TestUploadDownstreamFirstAndShutdown(t *testing.T) {
	s, _ := testService(t, nil)
	u, err := s.subscribe("request", "inference-poll", s.runInferenceUpload)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := s.subscribe("request", "inference-poll", s.runInferenceUpload); connect.CodeOf(err) != connect.CodeAlreadyExists {
		t.Fatal("duplicate subscriber accepted")
	}
	s.detach("request", u, true)
	if _, err := s.subscribe("request", "classic-poll", s.runClassicUpload); err == nil {
		t.Fatal("protocol switched")
	}
	if _, err := s.subscribe("request", "inference-poll", s.runInferenceUpload); err != nil {
		t.Fatal(err)
	}
	s.Close()
	select {
	case _, ok := <-u.output:
		if ok {
			t.Fatal("output after shutdown")
		}
	case <-time.After(2 * time.Second):
		t.Fatal("shutdown stalled")
	}
	if _, err := s.subscribe("late", "inference-poll", s.runInferenceUpload); err == nil || !errors.Is(u.ctx.Err(), context.Canceled) {
		t.Fatal("accepted after shutdown")
	}
}
