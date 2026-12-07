package observations

import (
	"database/sql"
	"encoding/json"
	"errors"
	"strings"

	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/externalapi"
)

// Each JSON document has a fixed metadata-only schema defined in externalapi.
// All filtering is parameterized and the cursor is independent of wall clock time.
type Store struct{ db *sql.DB }

type Filter struct {
	Model    string
	Session  string
	Provider string
	AfterMS  int64
	BeforeMS int64
	Cursor   int64
	Limit    int
}

type Page struct {
	Rows       []externalapi.Observation `json:"rows"`
	NextCursor *int64                    `json:"nextCursor,omitempty"`
}

type Totals struct {
	EstimatedCosts   map[string]float64 `json:"estimatedCosts"`
	PricedAttempts   int64              `json:"pricedAttempts"`
	Requests         int64              `json:"requests"`
	Attempts         int64              `json:"attempts"`
	WithUsage        int64              `json:"withUsage"`
	InputTokens      *int64             `json:"inputTokens"`
	OutputTokens     *int64             `json:"outputTokens"`
	CacheReadTokens  *int64             `json:"cacheReadTokens"`
	CacheWriteTokens *int64             `json:"cacheWriteTokens"`
	ReasoningTokens  *int64             `json:"reasoningTokens"`
}

func New(db *sql.DB) (*Store, error) {
	_, err := db.Exec("CREATE TABLE IF NOT EXISTS request_observations (seq INTEGER PRIMARY KEY AUTOINCREMENT, request_id TEXT NOT NULL UNIQUE, at_ms INTEGER NOT NULL, model TEXT NOT NULL, session_hash TEXT NOT NULL, metadata TEXT NOT NULL); CREATE INDEX IF NOT EXISTS observations_time ON request_observations(at_ms,seq)")
	if err != nil {
		return nil, err
	}
	return &Store{db: db}, nil
}

func (s *Store) Save(v externalapi.Observation) error {
	if strings.TrimSpace(v.RequestID) == "" {
		return errors.New("missing observation ID")
	}
	body, err := json.Marshal(v)
	if err != nil {
		return err
	}
	_, err = s.db.Exec("INSERT INTO request_observations(request_id,at_ms,model,session_hash,metadata) VALUES(?,?,?,?,?) ON CONFLICT(request_id) DO NOTHING", v.RequestID, v.TimestampUnixMS, v.ModelID, v.SessionHash, string(body))
	return err
}

func (f Filter) conditions() (string, []any) {
	clauses := []string{"1=1"}
	args := []any{}
	for _, item := range []struct {
		expr  string
		value string
	}{{"model=?", f.Model}, {"session_hash=?", f.Session}, {"EXISTS (SELECT 1 FROM json_each(metadata,'$.attempts') WHERE json_extract(value,'$.providerId')=?)", f.Provider}} {
		if item.value != "" {
			clauses = append(clauses, item.expr)
			args = append(args, item.value)
		}
	}
	if f.AfterMS > 0 {
		clauses = append(clauses, "at_ms>=?")
		args = append(args, f.AfterMS)
	}
	if f.BeforeMS > 0 {
		clauses = append(clauses, "at_ms<?")
		args = append(args, f.BeforeMS)
	}
	if f.Cursor > 0 {
		clauses = append(clauses, "seq<?")
		args = append(args, f.Cursor)
	}
	return strings.Join(clauses, " AND "), args
}

func (s *Store) List(f Filter) (Page, error) {
	if f.Limit <= 0 {
		f.Limit = 50
	}
	if f.Limit > 200 {
		f.Limit = 200
	}
	where, args := f.conditions()
	args = append(args, f.Limit+1)
	rows, err := s.db.Query("SELECT seq,metadata FROM request_observations WHERE "+where+" ORDER BY seq DESC LIMIT ?", args...)
	if err != nil {
		return Page{}, err
	}
	defer rows.Close()
	page := Page{Rows: []externalapi.Observation{}}
	var last int64
	for rows.Next() {
		if len(page.Rows) == f.Limit {
			page.NextCursor = &last
			break
		}
		var raw string
		var v externalapi.Observation
		if err = rows.Scan(&last, &raw); err != nil {
			return Page{}, err
		}
		if err = json.Unmarshal([]byte(raw), &v); err != nil {
			return Page{}, err
		}
		page.Rows = append(page.Rows, v)
	}
	return page, rows.Err()
}

func add(dst **int64, v *int64) {
	if v != nil {
		if *dst == nil {
			*dst = new(int64)
		}
		**dst += *v
	}
}

func (s *Store) Summary(f Filter) (Totals, error) {
	f.Cursor = 0
	where, args := f.conditions()
	rows, err := s.db.Query("SELECT metadata FROM request_observations WHERE "+where, args...)
	if err != nil {
		return Totals{}, err
	}
	defer rows.Close()
	out := Totals{EstimatedCosts: make(map[string]float64)}
	for rows.Next() {
		var raw string
		var v externalapi.Observation
		if err = rows.Scan(&raw); err != nil {
			return Totals{}, err
		}
		if err = json.Unmarshal([]byte(raw), &v); err != nil {
			return Totals{}, err
		}
		out.Requests++
		hadUsage := false
		for _, a := range v.Attempts {
			if f.Provider != "" && a.ProviderID != f.Provider {
				continue
			}
			out.Attempts++
			if a.EstimatedCost != nil && a.Currency != "" {
				out.PricedAttempts++
				out.EstimatedCosts[a.Currency] += *a.EstimatedCost
			}
			u := a.Usage
			hadUsage = hadUsage || u.InputTokens != nil || u.OutputTokens != nil || u.CacheReadTokens != nil || u.CacheWriteTokens != nil || u.ReasoningTokens != nil
			add(&out.InputTokens, u.InputTokens)
			add(&out.OutputTokens, u.OutputTokens)
			add(&out.CacheReadTokens, u.CacheReadTokens)
			add(&out.CacheWriteTokens, u.CacheWriteTokens)
			add(&out.ReasoningTokens, u.ReasoningTokens)
		}
		if hadUsage {
			out.WithUsage++
		}
	}
	return out, rows.Err()
}
