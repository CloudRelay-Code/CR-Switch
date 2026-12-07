package server

import (
	"encoding/json"
	"errors"
	"io"
	"log"
	"net/http"
	"net/url"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"unicode"

	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/access"
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/config"
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/externalapi"
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/observations"
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/routing"
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/store"
)

type Server struct {
	keys    store.Keys
	db      *store.Store
	data    *observations.Store
	current atomic.Pointer[config.Snapshot]
	writes  sync.Mutex
	chat    *externalapi.Handler
	admin   http.Handler
}

func New(db *store.Store, keys store.Keys) (*Server, error) {
	if !access.Accepts("chat", keys.Chat, keys.Chat, keys.Admin) {
		return nil, errors.New("invalid gateway credentials")
	}
	data, err := observations.New(db.DB())
	if err != nil {
		return nil, err
	}
	s := &Server{db: db, data: data, keys: keys}
	if err = s.reload(); err != nil {
		return nil, err
	}
	s.chat = externalapi.NewHandler(func() config.Snapshot { return *s.current.Load() }, func(v externalapi.Observation) {
		if e := s.data.Save(v); e != nil {
			log.Print("cursor gateway: observation persistence failed")
		}
	})
	mux := http.NewServeMux()
	mux.HandleFunc("GET /admin/v1/config", s.view)
	mux.HandleFunc("PUT /admin/v1/config", s.publish)
	mux.HandleFunc("POST /admin/v1/routes/preview", s.preview)
	mux.HandleFunc("GET /admin/v1/requests", s.requests)
	mux.HandleFunc("GET /admin/v1/routes/decisions", s.requests)
	mux.HandleFunc("GET /admin/v1/usage", s.usage)
	mux.HandleFunc("POST /admin/v1/balance", s.balance)
	s.admin = mux
	return s, nil
}

func (s *Server) reload() error {
	rev, body, err := s.db.Current()
	if err != nil {
		return err
	}
	snap := config.Snapshot{Policy: routing.DefaultPolicy(), Routes: []config.Route{}}
	if len(body) > 0 {
		if err = json.Unmarshal(body, &snap); err != nil {
			return err
		}
	}
	snap.Revision = rev
	snap.SessionHashKey = s.db.SessionKey()
	s.current.Store(&snap)
	return nil
}

func reply(w http.ResponseWriter, status int, v any) {
	w.Header().Set("Content-Type", "application/json")
	w.Header().Set("Cache-Control", "no-store")
	w.WriteHeader(status)
	_ = json.NewEncoder(w).Encode(v)
}
func fail(w http.ResponseWriter, status int, code string) {
	reply(w, status, map[string]string{"error": code})
}

func (s *Server) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	scope := "chat"
	target := http.Handler(s.chat)
	if strings.HasPrefix(r.URL.Path, "/admin/") {
		scope = "admin"
		target = s.admin
	} else if !strings.HasPrefix(r.URL.Path, "/v1/") {
		fail(w, 404, "not_found")
		return
	}
	key := r.Header.Get("X-API-Key")
	if v := r.Header.Get("Authorization"); v != "" {
		scheme, value, ok := strings.Cut(v, " ")
		if !ok || !strings.EqualFold(scheme, "Bearer") || key != "" {
			fail(w, 401, "unauthorized")
			return
		}
		key = value
	}
	if !access.Accepts(scope, key, s.keys.Chat, s.keys.Admin) {
		fail(w, 401, "unauthorized")
		return
	}
	target.ServeHTTP(w, r)
}

func readJSON(w http.ResponseWriter, r *http.Request, v any) bool {
	decoder := json.NewDecoder(http.MaxBytesReader(w, r.Body, 1<<20))
	decoder.DisallowUnknownFields()
	if err := decoder.Decode(v); err != nil {
		fail(w, 400, "invalid_json")
		return false
	}
	var extra any
	if err := decoder.Decode(&extra); err != io.EOF {
		fail(w, 400, "invalid_json")
		return false
	}
	return true
}

func nameOK(s string) bool {
	return s != "" && len(s) <= 512 && !strings.ContainsFunc(s, unicode.IsControl)
}

func validate(routes []config.Route) bool {
	if len(routes) > 512 {
		return false
	}
	ids := map[[2]string]bool{}
	for _, r := range routes {
		identity := [2]string{r.ID, r.Model}
		if !nameOK(r.ID) || !nameOK(r.Model) || !nameOK(r.UpstreamModel) || ids[identity] || r.Provider() == "" || r.Concurrency < 0 || r.Concurrency > 4096 {
			return false
		}
		ids[identity] = true
		u, err := url.Parse(r.BaseURL)
		if err != nil || u.Hostname() == "" || u.User != nil || u.RawQuery != "" || u.Fragment != "" || (u.Scheme != "https" && u.Scheme != "http") {
			return false
		}
		if len(r.Slots) == 0 || len(r.Slots) > 64 {
			return false
		}
		slots := map[string]bool{}
		for _, slot := range r.Slots {
			if !nameOK(slot.ID) || slots[slot.ID] || strings.TrimSpace(slot.Key) == "" || len(slot.Key) > 32768 || strings.ContainsFunc(slot.Key, unicode.IsControl) {
				return false
			}
			slots[slot.ID] = true
		}
	}
	return true
}

func (s *Server) view(w http.ResponseWriter, _ *http.Request) {
	current := s.current.Load()
	routes := make([]map[string]any, 0, len(current.Routes))
	for _, r := range current.Routes {
		var slots []map[string]string
		for _, slot := range r.Slots {
			slots = append(slots, map[string]string{"id": slot.ID})
		}
		routes = append(routes, map[string]any{"id": r.ID, "model": r.Model, "protocol": r.Protocol, "baseUrl": r.BaseURL, "upstreamModel": r.UpstreamModel, "enabled": r.Enabled, "slots": slots})
	}
	reply(w, 200, map[string]any{"revision": current.Revision, "routes": routes, "policy": current.Policy})
}

func (s *Server) publish(w http.ResponseWriter, r *http.Request) {
	var body struct {
		OperationID      string          `json:"operationId"`
		ExpectedRevision *int64          `json:"expectedRevision"`
		Routes           []config.Route  `json:"routes"`
		Policy           *routing.Policy `json:"policy"`
	}
	if !readJSON(w, r, &body) {
		return
	}
	if body.ExpectedRevision == nil || body.Routes == nil || !validate(body.Routes) {
		fail(w, 400, "invalid_configuration")
		return
	}
	policy := routing.DefaultPolicy()
	if body.Policy != nil {
		var err error
		policy, err = routing.NormalizePolicy(*body.Policy)
		if err != nil {
			fail(w, 400, "invalid_routing_policy")
			return
		}
	}
	snapshot := config.Snapshot{Routes: body.Routes, Policy: policy}
	raw, err := json.Marshal(snapshot)
	if err != nil {
		fail(w, 400, "invalid_configuration")
		return
	}
	s.writes.Lock()
	defer s.writes.Unlock()
	rev, err := s.db.Publish(body.OperationID, *body.ExpectedRevision, raw)
	switch {
	case errors.Is(err, store.ErrConflict):
		fail(w, 409, "revision_conflict")
		return
	case errors.Is(err, store.ErrInvalid):
		fail(w, 400, "invalid_publication")
		return
	case err != nil:
		fail(w, 500, "publication_failed")
		return
	}
	if rev > s.current.Load().Revision {
		snapshot.Revision = rev
		snapshot.SessionHashKey = s.db.SessionKey()
		s.current.Store(&snapshot)
	}
	reply(w, 200, map[string]int64{"revision": rev})
}

func (s *Server) preview(w http.ResponseWriter, r *http.Request) {
	var query routing.PreviewRequest
	if !readJSON(w, r, &query) {
		return
	}
	result, err := s.chat.Preview(query)
	if err != nil {
		fail(w, 404, "model_not_found")
		return
	}
	reply(w, 200, result)
}

func queryFilter(w http.ResponseWriter, r *http.Request) (observations.Filter, bool) {
	q := r.URL.Query()
	f := observations.Filter{Model: q.Get("model"), Session: q.Get("session"), Provider: q.Get("provider")}
	for _, p := range []struct {
		name string
		dst  *int64
	}{{"cursor", &f.Cursor}, {"from", &f.AfterMS}, {"before", &f.BeforeMS}} {
		if v := q.Get(p.name); v != "" {
			n, e := strconv.ParseInt(v, 10, 64)
			if e != nil || n < 0 {
				fail(w, 400, "invalid_filter")
				return f, false
			}
			*p.dst = n
		}
	}
	if v := q.Get("limit"); v != "" {
		n, e := strconv.Atoi(v)
		if e != nil || n < 1 || n > 200 {
			fail(w, 400, "invalid_limit")
			return f, false
		}
		f.Limit = n
	}
	return f, true
}
func (s *Server) requests(w http.ResponseWriter, r *http.Request) {
	f, ok := queryFilter(w, r)
	if !ok {
		return
	}
	page, e := s.data.List(f)
	if e != nil {
		fail(w, 500, "observations_unavailable")
		return
	}
	if r.URL.Path == "/admin/v1/routes/decisions" {
		rows := make([]routing.DecisionRecord, 0, len(page.Rows))
		for _, v := range page.Rows {
			rows = append(rows, v.Decision)
		}
		reply(w, 200, map[string]any{"rows": rows, "nextCursor": page.NextCursor})
		return
	}
	reply(w, 200, page)
}
func (s *Server) usage(w http.ResponseWriter, r *http.Request) {
	f, ok := queryFilter(w, r)
	if !ok {
		return
	}
	v, e := s.data.Summary(f)
	if e != nil {
		fail(w, 500, "observations_unavailable")
		return
	}
	reply(w, 200, v)
}
