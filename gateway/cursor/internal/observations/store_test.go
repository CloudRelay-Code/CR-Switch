package observations

import (
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/externalapi"
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/store"
	"testing"
)

func TestUsagePagingAndUnknowns(t *testing.T) {
	dir := t.TempDir()
	if _, err := store.Init(dir); err != nil {
		t.Fatal(err)
	}
	db, err := store.Open(dir)
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	s, err := New(db.DB())
	if err != nil {
		t.Fatal(err)
	}
	zero := int64(0)
	fee := 0.0
	for _, obs := range []externalapi.Observation{
		{RequestID: "first", TimestampUnixMS: 7, ModelID: "m", Attempts: []externalapi.Attempt{{ProviderID: "a", Usage: externalapi.Usage{OutputTokens: &zero}, EstimatedCost: &fee, Currency: "USD"}}},
		{RequestID: "second", TimestampUnixMS: 7, ModelID: "m", Attempts: []externalapi.Attempt{{ProviderID: "b"}}},
		{RequestID: "second", TimestampUnixMS: 7, ModelID: "m"},
	} {
		if err := s.Save(obs); err != nil {
			t.Fatal(err)
		}
	}
	page, err := s.List(Filter{Limit: 1})
	if err != nil || len(page.Rows) != 1 || page.Rows[0].RequestID != "second" || page.NextCursor == nil {
		t.Fatal(page, err)
	}
	next, err := s.List(Filter{Limit: 1, Cursor: *page.NextCursor})
	if err != nil || next.Rows[0].RequestID != "first" || next.NextCursor != nil {
		t.Fatal(next, err)
	}
	totals, err := s.Summary(Filter{})
	if err != nil || totals.Requests != 2 || totals.WithUsage != 1 || totals.InputTokens != nil || totals.OutputTokens == nil || *totals.OutputTokens != 0 || totals.PricedAttempts != 1 || len(totals.EstimatedCosts) != 1 || totals.EstimatedCosts["USD"] != 0 {
		t.Fatal(totals, err)
	}
	totals, err = s.Summary(Filter{Provider: "b"})
	if err != nil || totals.Requests != 1 || totals.WithUsage != 0 || totals.OutputTokens != nil || len(totals.EstimatedCosts) != 0 {
		t.Fatal(totals, err)
	}
}
