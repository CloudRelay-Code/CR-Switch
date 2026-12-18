package agent

import (
	"bufio"
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"io"
	"net"
	"net/http"
	"strings"
	"sync"
	"sync/atomic"
	"time"
)

type frame struct {
	Kind string          `json:"kind"`
	ID   uint64          `json:"id,omitempty"`
	Data json.RawMessage `json:"data,omitempty"`
}
type Ask func(context.Context, string, any, any) error

// One reader dispatches replies, concurrent callers serialize output frames.
type bus struct {
	seq     atomic.Uint64
	pending sync.Map
	mu      sync.Mutex
	out     io.Writer
	done    <-chan struct{}
	stopped bool
}

func (b *bus) emit(f frame) error {
	b.mu.Lock()
	defer b.mu.Unlock()
	if b.stopped {
		return io.ErrClosedPipe
	}
	b.stopped = f.Kind == "stopped"
	return json.NewEncoder(b.out).Encode(f)
}
func (b *bus) deliver(f frame) {
	if v, ok := b.pending.LoadAndDelete(f.ID); ok {
		v.(chan frame) <- f
	}
}
func (b *bus) ask(ctx context.Context, kind string, q, a any) error {
	data, err := json.Marshal(q)
	if err != nil {
		return err
	}
	id := b.seq.Add(1)
	ch := make(chan frame, 1)
	b.pending.Store(id, ch)
	defer b.pending.Delete(id)
	if err = b.emit(frame{Kind: kind, ID: id, Data: data}); err != nil {
		return err
	}
	select {
	case r := <-ch:
		if len(r.Data) == 0 || json.Unmarshal(r.Data, a) != nil {
			return errors.New("invalid_reply")
		}
		return nil
	case <-ctx.Done():
		return ctx.Err()
	case <-b.done:
		return io.EOF
	case <-time.After(5 * time.Second):
		return errors.New("parent_timeout")
	}
}

func (b *bus) notify(kind string, data any) error {
	raw, err := json.Marshal(data)
	if err != nil {
		return errors.New("invalid_message")
	}
	return b.emit(frame{Kind: kind, Data: raw})
}

func (b *bus) peer(ctx context.Context, client, proxy uint16) bool {
	var answer struct{ Allow bool }
	err := b.ask(ctx, "peer", map[string]uint16{"clientPort": client, "proxyPort": proxy}, &answer)
	return err == nil && answer.Allow
}

// Serve runs one desktop session on private pipes. Possession of the
// listening port is never sufficient for inference or tunneling.
func Serve(in io.Reader, out io.Writer) error {
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	b := &bus{out: out, done: ctx.Done()}
	scanner := bufio.NewScanner(in)
	scanner.Buffer(make([]byte, 4096), 4<<20)
	var s *instance
	var svc *Service
	defer func() {
		cancel()
		if s != nil {
			s.Close()
		}
		if svc != nil {
			svc.Close()
		}
	}()
	for scanner.Scan() {
		var f frame
		d := json.NewDecoder(bytes.NewReader(scanner.Bytes()))
		d.DisallowUnknownFields()
		if d.Decode(&f) != nil || d.Decode(new(any)) != io.EOF {
			return errors.New("invalid_frame")
		}
		if s != nil {
			if f.Kind == "stop" {
				break
			}
			if f.Kind != "reply" || f.ID == 0 {
				return errors.New("invalid_reply")
			}
			b.deliver(f)
			continue
		}
		if f.ID != 0 || len(f.Data) > 0 || (f.Kind != "check" && f.Kind != "start") {
			return errors.New("invalid_mode")
		}
		var local http.Handler
		if f.Kind == "start" {
			svc = newService(b.ask, b.notify)
			local = svc.routes()
		}
		handler := http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
			mode := classify(strings.ToLower(r.TLS.ServerName), r.Method, r.URL.Path)
			protocol := map[action]string{catalog: "catalog", classic: "classic", inference: "inference", appendRPC: "upload"}[mode]
			_, method, _ := strings.Cut(strings.TrimPrefix(r.URL.Path, "/"), "/")
			if b.notify("seen", map[string]string{"protocol": protocol, "method": method}) != nil || local == nil {
				w.WriteHeader(http.StatusServiceUnavailable)
				return
			}
			local.ServeHTTP(w, r)
		})
		var err error
		s, err = start(ctx, b.peer, handler)
		if err != nil {
			return errors.New("local_start_failed")
		}
		if err = b.notify("ready", map[string]any{"port": s.ln.Addr().(*net.TCPAddr).Port, "certPem": s.certPem}); err != nil {
			return errors.New("parent_closed")
		}
	}
	if scanner.Err() != nil || s == nil {
		return errors.New("control_read_failed")
	}
	cancel()
	s.Close()
	if svc != nil {
		svc.Close()
		svc = nil
	}
	return b.emit(frame{Kind: "stopped"})
}
