package agent

import (
	"context"
	"errors"
	"io"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
	"time"

	"connectrpc.com/connect"
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/agent/wire/ai"
	"google.golang.org/protobuf/proto"
)

func localRPC(t *testing.T, s *Service, h2 bool) (context.Context, *httptest.Server) {
	t.Helper()
	server := httptest.NewUnstartedServer(s.routes())
	server.EnableHTTP2 = h2
	server.StartTLS()
	t.Cleanup(server.Close)
	ctx, cancel := context.WithTimeout(t.Context(), 7*time.Second)
	t.Cleanup(cancel)
	return ctx, server
}

func TestTransportMenuReadAndStream(t *testing.T) {
	s, f := testService(t, nil)
	ctx, server := localRPC(t, s, true)
	client := server.Client()
	base := server.URL + "/aiserver.v1.AiService/"
	available, err := connect.NewClient[ai.AvailableModelsRequest, ai.AvailableModelsResponse](client, base+"AvailableModels").CallUnary(ctx, connect.NewRequest(&ai.AvailableModelsRequest{}))
	if err != nil || len(available.Msg.Models) != 2 || available.Msg.Models[0].GetName() != "A" || available.Msg.Models[1].GetServerModelName() != "B" {
		t.Fatal("menu", err)
	}
	usable, err := connect.NewClient[ai.GetUsableModelsRequest, ai.GetUsableModelsResponse](client, base+"GetUsableModels").CallUnary(ctx, connect.NewRequest(&ai.GetUsableModelsRequest{}))
	if err != nil || len(usable.Msg.Models) != 2 || usable.Msg.Models[1].GetModelName() != "B" {
		t.Fatal("usable models", err)
	}
	def, err := connect.NewClient[ai.GetDefaultModelRequest, ai.GetDefaultModelResponse](client, base+"GetDefaultModel").CallUnary(ctx, connect.NewRequest(&ai.GetDefaultModelRequest{}))
	if err != nil || def.Msg.Model != "auto" || f.count.Load() != 0 || len(f.grants) != 0 {
		t.Fatal("default model or paid menu", err)
	}
	req := nativeQuestion()
	req.ModelId = proto.String("A")
	stream, err := connect.NewClient[ai.InferenceStreamRequest, ai.InferenceStreamResponse](client, server.URL+"/aiserver.v1.InferenceService/Stream").CallServerStream(ctx, connect.NewRequest(req))
	if err != nil {
		t.Fatal(err)
	}
	defer stream.Close()
	var text strings.Builder
	for stream.Receive() {
		text.WriteString(stream.Msg().GetTextPart().GetText())
	}
	if stream.Err() != nil || text.String() != "one two" || f.count.Load() != 1 {
		t.Fatal("single stream", stream.Err())
	}
}

func TestTransportInferenceBidi(t *testing.T) {
	s, f := testService(t, func(_ int, w http.ResponseWriter, r *http.Request) {
		if r.Header.Get("Cookie") != "" || r.Header.Get("Authorization") != "Bearer synthetic-key-A" || r.Header.Get("X-Cursor-Device-ID") != "" {
			t.Error("forwarded client credentials")
		}
		nativeResponse(w)
	})
	ctx, server := localRPC(t, s, true)
	stream := connect.NewClient[inferenceInput, inferenceOutput](server.Client(), server.URL+"/aiserver.v1.InferenceService/RunInference").CallBidiStream(ctx)
	defer stream.CloseResponse()
	stream.RequestHeader().Set("Authorization", "Bearer SYNTHETIC-PRIVATE")
	stream.RequestHeader().Set("Cookie", "SYNTHETIC-PRIVATE")
	stream.RequestHeader().Set("X-Cursor-Device-ID", "SYNTHETIC-PRIVATE")
	if err := stream.Send(nativeFirst("A")); err != nil {
		t.Fatal(err)
	}
	first, err := stream.Receive()
	if err != nil || first.GetRunReady() == nil || f.count.Load() != 0 {
		t.Fatal("handshake", err)
	}
	if err := stream.Send(nativeInvoke("id", nativeQuestion())); err != nil {
		t.Fatal(err)
	}
	if err := stream.CloseRequest(); err != nil {
		t.Fatal(err)
	}
	var ends int
	for {
		msg, err := stream.Receive()
		if errors.Is(err, io.EOF) {
			break
		}
		if err != nil {
			t.Fatal(err)
		}
		if end := msg.GetInvocationEnd(); end != nil && end.Error == nil {
			ends++
		}
	}
	if ends != 1 || f.count.Load() != 1 {
		t.Fatal("request EOF lost response")
	}
}
