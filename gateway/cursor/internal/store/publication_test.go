package store

import (
	"bytes"
	"errors"
	"os"
	"path/filepath"
	"testing"
)

func TestPublishRevisionAndSecretPersistence(t *testing.T) {
	dir := t.TempDir()
	keys, err := Init(dir)
	if err != nil {
		t.Fatal(err)
	}
	again, err := Init(dir)
	if err != nil || keys.Chat != again.Chat || keys.Admin != again.Admin || keys.Chat == keys.Admin {
		t.Fatalf("invalid init: %v", err)
	}
	s, err := Open(dir)
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()
	payload := []byte(`{"routes":[{"id":"a","slots":[{"id":"p","key":"SYNTHETIC_SECRET_MARKER"}]}]}`)
	rev, err := s.Publish("same-operation", 0, payload)
	if err != nil || rev != 1 {
		t.Fatalf("publish %d %v", rev, err)
	}
	rev, err = s.Publish("same-operation", 0, payload)
	if err != nil || rev != 1 {
		t.Fatalf("retry %d %v", rev, err)
	}
	if _, err = s.Publish("same-operation", 1, []byte("{}")); !errors.Is(err, ErrConflict) {
		t.Fatalf("mismatch: %v", err)
	}
	if _, err = s.Publish("stale", 0, payload); !errors.Is(err, ErrConflict) {
		t.Fatalf("stale: %v", err)
	}
	gotRev, got, err := s.Current()
	if err != nil || gotRev != 1 || !bytes.Equal(got, payload) {
		t.Fatalf("reload: %d %v", gotRev, err)
	}
	for _, name := range []string{"gateway.sqlite", "gateway.sqlite-wal", "gateway.sqlite-shm"} {
		raw, err := os.ReadFile(filepath.Join(dir, name))
		if err == nil && bytes.Contains(raw, []byte("SYNTHETIC_SECRET_MARKER")) {
			t.Fatalf("plaintext in %s", name)
		}
	}
}

func TestConcurrentExpectedRevision(t *testing.T) {
	d := t.TempDir()
	if _, err := Init(d); err != nil {
		t.Fatal(err)
	}
	s, err := Open(d)
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()
	done := make(chan error, 2)
	for _, op := range []string{"one", "two"} {
		go func(op string) { _, e := s.Publish(op, 0, []byte("{}")); done <- e }(op)
	}
	failures := 0
	for range 2 {
		if err := <-done; err != nil {
			if !errors.Is(err, ErrConflict) {
				t.Fatal(err)
			}
			failures++
		}
	}
	if failures != 1 {
		t.Fatalf("conflicts = %d", failures)
	}
}
