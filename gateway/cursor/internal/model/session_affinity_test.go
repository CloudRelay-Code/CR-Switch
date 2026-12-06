package model

import (
	"testing"
	"time"
)

func TestSessionAffinityKeyRequiresConversation(t *testing.T) {
	if sessionAffinityKey("", "model-a") != "" {
		t.Fatal("empty conversation must disable affinity")
	}
	if sessionAffinityKey("conv-1", "") != "conv-1\x00" {
		t.Fatalf("unexpected key with empty model: %q", sessionAffinityKey("conv-1", ""))
	}
}

func TestSessionAffinityExpiresAfterTTL(t *testing.T) {
	affinity := &sessionAffinity{}
	key := sessionAffinityKey("conv-1", "model-a")
	affinity.record(key, "fingerprint", time.Now())
	if got := affinity.fingerprintOf(key, time.Now()); got != "fingerprint" {
		t.Fatalf("fresh affinity fingerprint = %q", got)
	}
	if got := affinity.fingerprintOf(key, time.Now().Add(sessionAffinityTTL+time.Second)); got != "" {
		t.Fatalf("expired affinity still sticky: %q", got)
	}
	// 过期条目应被清理，不残留
	affinity.mu.Lock()
	defer affinity.mu.Unlock()
	if _, exists := affinity.byKey[key]; exists {
		t.Fatal("expired affinity entry was not cleaned up")
	}
}
