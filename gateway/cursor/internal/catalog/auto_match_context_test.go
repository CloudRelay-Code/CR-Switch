package catalog

import "testing"

func TestAutoMatchKeepsUserSmallerWindow(t *testing.T) {
	got := Match(Selection{ID: "deepseek-v4-flash", ConfiguredWindow: 200000}, nil)
	if got.EffectiveWindow != 200000 || got.KnownWindow != 1000000 {
		t.Fatalf("wrong capability: %+v", got)
	}
}
func TestAutoMatchDowngradesOverfilledWindow(t *testing.T) {
	got := Match(Selection{ID: "deepseek-v4-flash", ConfiguredWindow: 2000000}, nil)
	if got.EffectiveWindow != 1000000 || got.ConfiguredWindow != 2000000 {
		t.Fatalf("wrong capability: %+v", got)
	}
}
