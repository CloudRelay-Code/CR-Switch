package agent

import (
	"bytes"
	"context"
	"encoding/hex"
	"errors"
	"net/http"
	"strings"
	"time"

	"connectrpc.com/connect"
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/agent/wire/ai"
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/agent/wire/av"
	"google.golang.org/protobuf/proto"
)

var errUpload = connect.NewError(connect.CodeInvalidArgument, errors.New("bad_upload"))

func payload(text string, binary []byte) ([]byte, error) {
	text = strings.TrimSpace(text)
	if len(text) > 2*messageLimit || len(binary) > messageLimit {
		return nil, errUpload
	}
	if text != "" {
		decoded, err := hex.DecodeString(text)
		if err != nil || len(binary) > 0 && !bytes.Equal(binary, decoded) {
			return nil, errUpload
		}
		return decoded, nil
	}
	if len(binary) == 0 {
		return nil, errUpload
	}
	return binary, nil
}

type uploadQueue struct {
	next    int64
	pending map[int64][]byte
	ready   [][]byte
}

func (q *uploadQueue) append(n int64, p []byte) error {
	if n < 0 || n-q.next > 32 || len(p) == 0 || len(p) > messageLimit {
		return errUpload
	}
	if n < q.next {
		return nil
	}
	if q.pending == nil {
		q.pending = map[int64][]byte{}
	}
	if prev := q.pending[n]; prev != nil && !bytes.Equal(prev, p) {
		return errUpload
	}
	q.pending[n] = p
	for q.pending[q.next] != nil {
		q.ready = append(q.ready, q.pending[q.next])
		delete(q.pending, q.next)
		q.next++
	}
	return nil
}

// Uploads are opaque until the first downstream RPC specifies the family.
// Only one downstream can consume a request, including between long polls.
type upload struct {
	ctx      context.Context
	cancel   context.CancelFunc
	timer    *time.Timer
	method   string
	attached bool
	queue    uploadQueue
	buffered int
	input    chan []byte
	output   chan proto.Message
	seq      int64
	err      error // read only after output closes
}

type startUpload func(*upload) error

// All registry changes and idle timers are serialized under Service.mu.
func (s *Service) getUpload(id string) (*upload, error) {
	if id == "" || strings.TrimSpace(id) != id || len(id) > 256 {
		return nil, errUpload
	}
	if s.ctx.Err() != nil {
		return nil, rpcError(context.Canceled)
	}
	if u := s.uploads[id]; u != nil {
		return u, nil
	}
	if s.finished[id] {
		return nil, connect.NewError(connect.CodeFailedPrecondition, errors.New("session_ended"))
	}
	if len(s.uploads) >= 128 || len(s.finished) >= 65536 {
		return nil, connect.NewError(connect.CodeResourceExhausted, errors.New("session_limit"))
	}
	if s.uploads == nil {
		s.uploads = map[string]*upload{}
		s.finished = map[string]bool{}
	}
	ctx, cancel := context.WithCancel(s.ctx)
	u := &upload{ctx: ctx, cancel: cancel, input: make(chan []byte, 33), output: make(chan proto.Message, 16)}
	s.uploads[id] = u
	return u, nil
}

func (s *Service) dropUpload(id string, u *upload) {
	if s.uploads[id] != u {
		return
	}
	if u.timer != nil {
		u.timer.Stop()
	}
	delete(s.uploads, id)
	s.bufferedBytes -= u.buffered
	u.buffered = 0
	s.finished[id] = true
	u.cancel()
}

func (s *Service) idle(id string, u *upload) {
	if u.timer != nil {
		u.timer.Stop()
	}
	var timer *time.Timer
	timer = time.AfterFunc(time.Minute, func() {
		s.mu.Lock()
		defer s.mu.Unlock()
		if u.timer == timer {
			s.dropUpload(id, u)
		}
	})
	u.timer = timer
}

func (s *Service) appendUpload(ctx context.Context, r *connect.Request[ai.BidiAppendRequest]) (*connect.Response[ai.BidiAppendResponse], error) {
	req := r.Msg
	data, err := payload(req.Data, req.DataBinary)
	if err != nil {
		return nil, err
	}
	id := req.GetRequestId().GetRequestId()
	s.mu.Lock()
	defer s.mu.Unlock()
	if ctx.Err() != nil {
		return nil, rpcError(ctx.Err())
	}
	n := req.AppendSeqno
	if n < 0 || s.uploads[id] == nil && n > 32 {
		return nil, errUpload
	}
	u, err := s.getUpload(id)
	if err != nil {
		return nil, err
	}
	if !u.attached {
		s.idle(id, u)
	}
	fresh := n >= u.queue.next && u.queue.pending[n] == nil
	// Reserve capacity before advancing next. All ready frames therefore fit
	// in the channel, including a full out-of-order window with no reader.
	if fresh && (len(u.input)+len(u.queue.pending) >= cap(u.input) ||
		u.buffered+len(data) > 2*messageLimit || s.bufferedBytes+len(data) > 128<<20) {
		return nil, connect.NewError(connect.CodeResourceExhausted, errors.New("upload_limit"))
	}
	if err := u.queue.append(n, data); err != nil {
		return nil, err
	}
	if fresh {
		u.buffered += len(data)
		s.bufferedBytes += len(data)
	}
	for _, p := range u.queue.ready {
		u.input <- p
	}
	u.queue.ready = nil
	return connect.NewResponse(&ai.BidiAppendResponse{}), nil
}

func (s *Service) subscribe(id, method string, start startUpload) (*upload, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	u, err := s.getUpload(id)
	if err != nil {
		return nil, err
	}
	if u.attached || u.method != "" && u.method != method {
		return nil, connect.NewError(connect.CodeAlreadyExists, errors.New("session_conflict"))
	}
	if u.timer != nil {
		u.timer.Stop()
		u.timer = nil
	}
	u.attached = true
	if u.method == "" {
		u.method = method
		go func() {
			defer close(u.output)
			u.err = start(u)
		}()
	}
	return u, nil
}

func (s *Service) detach(id string, u *upload, keep bool) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.uploads[id] != u {
		return
	}
	if keep {
		u.attached = false
		s.idle(id, u)
	} else {
		s.dropUpload(id, u)
	}
}

func (s *Service) runInferenceUpload(u *upload) error { return decodeUpload(s, u, s.serveInference) }
func (s *Service) runClassicUpload(u *upload) error   { return decodeUpload(s, u, s.serveClassic) }

// Exactly one decoder and one sender are alive for the lifetime of an upload.
func decodeUpload[I, O any](s *Service, u *upload, serve runner[I, O]) error {
	ctx, cancel := context.WithCancel(u.ctx)
	defer cancel()
	in := make(chan *I)
	go func() {
		defer close(in)
		for {
			select {
			case <-ctx.Done():
				return
			case data := <-u.input:
				s.mu.Lock()
				if u.ctx.Err() != nil {
					s.mu.Unlock()
					return
				}
				u.buffered -= len(data)
				s.bufferedBytes -= len(data)
				s.mu.Unlock()
				m := new(I)
				if proto.Unmarshal(data, any(m).(proto.Message)) != nil {
					cancel()
					return
				}
				select {
				case in <- m:
				case <-ctx.Done():
					return
				}
			}
		}
	}()
	return serve(ctx, in, func(m *O) error {
		select {
		case u.output <- any(m).(proto.Message):
			return nil
		case <-ctx.Done():
			return ctx.Err()
		}
	})
}

func mountSplit[O any](mux *http.ServeMux, s *Service, base string, start startUpload) {
	mux.Handle(base+"SSE", NewLegacyRunSSEHandler(base+"SSE",
		func(ctx context.Context, r *connect.Request[ai.BidiRequestId], out *connect.ServerStream[O]) error {
			id := r.Msg.GetRequestId()
			u, err := s.subscribe(id, base+"SSE", start)
			if err != nil {
				return err
			}
			defer s.detach(id, u, false)
			out.ResponseHeader().Set("X-Cursor-Agent-Transport-Mode", "http1_sse")
			for {
				select {
				case <-ctx.Done():
					return rpcError(ctx.Err())
				case <-u.ctx.Done():
					return rpcError(u.ctx.Err())
				case m, ok := <-u.output:
					if !ok {
						return u.err
					}
					if err := out.Send(any(m).(*O)); err != nil {
						return rpcError(err)
					}
				}
			}
		}, connect.WithReadMaxBytes(messageLimit)))
	mux.Handle(base+"Poll", connect.NewServerStreamHandler(base+"Poll",
		func(ctx context.Context, r *connect.Request[ai.BidiPollRequest], out *connect.ServerStream[ai.BidiPollResponse]) error {
			id := r.Msg.GetRequestId().GetRequestId()
			u, err := s.subscribe(id, base+"Poll", start)
			if err != nil {
				return err
			}
			keep := false
			defer func() { s.detach(id, u, keep) }()
			out.ResponseHeader().Set("X-Cursor-Agent-Transport-Mode", "http1_poll")
			send := func(m proto.Message) error {
				raw, err := proto.Marshal(m)
				if err != nil {
					return rpcError(err)
				}
				if err := out.Send(&ai.BidiPollResponse{Seqno: u.seq, Data: hex.EncodeToString(raw)}); err != nil {
					return rpcError(err)
				}
				u.seq++
				return nil
			}
			timer := time.NewTimer(2 * time.Second)
			defer timer.Stop()
			for {
				select {
				case <-ctx.Done():
					return rpcError(ctx.Err())
				case <-u.ctx.Done():
					return rpcError(u.ctx.Err())
				case <-timer.C:
					if u.seq > 0 {
						var heartbeat proto.Message = inferenceHeartbeat(0)
						if base == classicRPC+"Run" {
							heartbeat = update(&av.Update{Heartbeat: new(av.Empty)})
						}
						if err := send(heartbeat); err != nil {
							return err
						}
					}
					keep = true
					return nil
				case m, ok := <-u.output:
					if !ok {
						if u.err != nil {
							return u.err
						}
						return out.Send(&ai.BidiPollResponse{Seqno: u.seq, Eof: proto.Bool(true)})
					}
					if err := send(m); err != nil {
						return err
					}
					if len(u.output) == 0 {
						keep = true
						return nil
					}
				}
			}
		}, connect.WithReadMaxBytes(messageLimit)))
}
