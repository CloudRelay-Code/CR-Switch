package config

import (
	"slices"
	"sync"
	"testing"
)

func TestSelectChannelsForModelExpandsAPIKeyPool(t *testing.T) {
	snapshot := Snapshot{Routes: []Route{{ID: "pooled", Model: "shared", Protocol: "chat", Enabled: true, Slots: []Slot{{ID: "a", Key: "primary"}, {ID: "b", Key: "secondary"}, {ID: "dup", Key: "primary"}, {ID: "empty"}, {ID: "c", Key: "third"}}}, {ID: "disabled", Model: "shared", Enabled: false, Slots: []Slot{{ID: "d", Key: "ignored"}}}}}
	var resolver Resolver
	for i := range 4 {
		cs := resolver.Order(Candidates(snapshot, "shared", "chat"), nil, false)
		if len(cs) != 3 || cs[0].Slot.ID != []string{"a", "b", "c", "a"}[i] {
			t.Fatal("rotation or deduplication failed", i)
		}
		ids := []string{cs[0].Slot.ID, cs[1].Slot.ID, cs[2].Slot.ID}
		slices.Sort(ids)
		if !slices.Equal(ids, []string{"a", "b", "c"}) {
			t.Fatal(ids)
		}
	}
}
func TestResolveConcurrentRotation(t *testing.T) {
	var resolver Resolver
	snapshot := Snapshot{Routes: []Route{{ID: "a", Model: "x", Protocol: "chat", Enabled: true, Slots: []Slot{{ID: "0", Key: "one"}, {ID: "1", Key: "two"}}}}}
	var wg sync.WaitGroup
	out := make(chan string, 100)
	for range 100 {
		wg.Go(func() { out <- resolver.Order(Candidates(snapshot, "x", "chat"), nil, false)[0].Slot.ID })
	}
	wg.Wait()
	close(out)
	count := 0
	for s := range out {
		if s == "0" {
			count++
		}
	}
	if count != 50 {
		t.Fatalf("first slot %d times", count)
	}
}
