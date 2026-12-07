package tunnel

import (
	"strconv"
	"testing"
	"time"
)

func TestLimiterAllowsUpToTheLimitWithinOneWindow(t *testing.T) {
	start := time.Date(2026, 12, 7, 12, 0, 0, 0, time.UTC)
	limit := newLimiter(3, time.Minute)
	for attempt := 1; attempt <= 3; attempt++ {
		if !limit.allow("203.0.113.7", start.Add(time.Duration(attempt)*time.Second)) {
			t.Fatalf("attempt %d was refused inside the allowance", attempt)
		}
	}
	if limit.allow("203.0.113.7", start.Add(4*time.Second)) {
		t.Fatal("the fourth attempt inside the window must be refused")
	}
}

func TestLimiterResetsOnTheNextWindow(t *testing.T) {
	start := time.Date(2026, 12, 7, 12, 0, 0, 0, time.UTC)
	limit := newLimiter(1, time.Minute)
	if !limit.allow("198.51.100.9", start) {
		t.Fatal("first attempt was refused")
	}
	if limit.allow("198.51.100.9", start.Add(30*time.Second)) {
		t.Fatal("second attempt inside the window must be refused")
	}
	if !limit.allow("198.51.100.9", start.Add(time.Minute)) {
		t.Fatal("the window should have reset")
	}
}

func TestLimiterTracksAddressesSeparately(t *testing.T) {
	now := time.Date(2026, 12, 7, 12, 0, 0, 0, time.UTC)
	limit := newLimiter(1, time.Minute)
	if !limit.allow("192.0.2.1", now) || !limit.allow("192.0.2.2", now) {
		t.Fatal("one address exhausted another address's allowance")
	}
}

func TestLimiterCollectsExpiredBuckets(t *testing.T) {
	start := time.Date(2026, 12, 7, 12, 0, 0, 0, time.UTC)
	limit := newLimiter(5, time.Minute)
	limit.allow("192.0.2.1", start)
	limit.allow("192.0.2.2", start)
	if len(limit.buckets) != 2 {
		t.Fatalf("buckets = %d, want 2", len(limit.buckets))
	}
	// The next attempt a full window later triggers the sweep.
	limit.allow("192.0.2.3", start.Add(2*time.Minute))
	if len(limit.buckets) != 1 {
		t.Fatalf("buckets = %d after the sweep, want 1", len(limit.buckets))
	}
}

func TestLimiterBucketsAreBounded(t *testing.T) {
	start := time.Date(2026, 12, 7, 12, 0, 0, 0, time.UTC)
	limit := newLimiter(5, time.Minute)
	// The key can be a forged address, so the bucket map must not grow with it.
	// Every key here is fresh, which is exactly the flood the cap exists for.
	for index := 0; index <= maxBuckets+50; index++ {
		limit.allow("key-"+strconv.Itoa(index), start.Add(time.Duration(index)*time.Millisecond))
	}
	if len(limit.buckets) != maxBuckets {
		t.Fatalf("buckets = %d, want the cap of %d", len(limit.buckets), maxBuckets)
	}
	// The newest keys are the ones still tracked; the oldest made way.
	if _, present := limit.buckets["key-0"]; present {
		t.Fatal("the oldest bucket should have been evicted")
	}
	if _, present := limit.buckets["key-"+strconv.Itoa(maxBuckets+50)]; !present {
		t.Fatal("the newest bucket should still be tracked")
	}
}
