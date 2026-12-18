package agent

import (
	"context"
	"errors"
	"io"
	"net/http"

	"connectrpc.com/connect"
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/agent/wire/ai"
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/agent/wire/av"
)

const (
	aiRPC        = "/aiserver.v1.AiService/"
	inferenceRPC = "/aiserver.v1.InferenceService/"
	classicRPC   = "/agent.v1.AgentService/"
	appendPath   = "/aiserver.v1.BidiService/BidiAppend"
	messageLimit = 8 << 20
)

func (s *Service) routes() http.Handler {
	mux := http.NewServeMux()
	mountMenu(mux, s, "AvailableModels", func(m Menu, r *ai.AvailableModelsRequest) *ai.AvailableModelsResponse {
		out := m.models()
		if r.UseModelParameters != nil && !*r.UseModelParameters {
			for _, row := range out.Models {
				row.ParameterDefinitions = nil
				row.Variants = nil
			}
		}
		return out
	})
	mountMenu(mux, s, "GetUsableModels", func(m Menu, _ *ai.GetUsableModelsRequest) *ai.GetUsableModelsResponse {
		out := new(ai.GetUsableModelsResponse)
		for _, r := range m.Rows {
			out.Models = append(out.Models, &ai.ModelDetails{ModelName: &r.ID})
		}
		return out
	})
	mountMenu(mux, s, "GetDefaultModel", func(Menu, *ai.GetDefaultModelRequest) *ai.GetDefaultModelResponse {
		return &ai.GetDefaultModelResponse{Model: "auto"}
	})
	mux.Handle(inferenceRPC+"Stream", connect.NewServerStreamHandler(inferenceRPC+"Stream",
		func(ctx context.Context, r *connect.Request[ai.InferenceStreamRequest], out *connect.ServerStream[ai.InferenceStreamResponse]) error {
			return s.stream(ctx, r.Msg, out.Send)
		}, connect.WithReadMaxBytes(messageLimit)))
	mountBidi(mux, inferenceRPC+"RunInference", s.serveInference)
	mountBidi(mux, classicRPC+"Run", s.serveClassic)
	mux.Handle(appendPath, connect.NewUnaryHandler(appendPath, s.appendUpload, connect.WithReadMaxBytes(3*messageLimit+4096)))
	mountSplit[inferenceOutput](mux, s, inferenceRPC+"RunInference", s.runInferenceUpload)
	mountSplit[av.Server](mux, s, classicRPC+"Run", s.runClassicUpload)
	return mux
}

func mountMenu[I, O any](mux *http.ServeMux, s *Service, method string, project func(Menu, *I) *O) {
	mux.Handle(aiRPC+method, connect.NewUnaryHandler(aiRPC+method, func(ctx context.Context, r *connect.Request[I]) (*connect.Response[O], error) {
		m, err := s.menu(ctx)
		if err != nil {
			return nil, rpcError(err)
		}
		return connect.NewResponse(project(m, r.Msg)), nil
	}, connect.WithReadMaxBytes(messageLimit)))
}

type runner[I, O any] func(context.Context, <-chan *I, func(*O) error) error

func mountBidi[I, O any](mux *http.ServeMux, path string, serve runner[I, O]) {
	handler := connect.NewBidiStreamHandler(path, bidi(serve), connect.WithReadMaxBytes(messageLimit))
	mux.HandleFunc(path, func(w http.ResponseWriter, r *http.Request) {
		if r.ProtoMajor != 2 {
			w.WriteHeader(http.StatusHTTPVersionNotSupported)
			return
		}
		handler.ServeHTTP(w, r)
	})
}

func bidi[I, O any](serve runner[I, O]) func(context.Context, *connect.BidiStream[I, O]) error {
	return func(parent context.Context, stream *connect.BidiStream[I, O]) error {
		ctx, cancel := context.WithCancel(parent)
		defer cancel()
		in := make(chan *I, 4)
		go func() {
			defer close(in)
			for {
				m, err := stream.Receive()
				if err != nil {
					if !errors.Is(err, io.EOF) {
						cancel()
					}
					return
				}
				select {
				case in <- m:
				case <-ctx.Done():
					return
				}
				if gm, ok := any(m).(*inferenceInput); ok && gm.GetFinishRun() != nil {
					return
				}
			}
		}()
		return serve(ctx, in, stream.Send)
	}
}
