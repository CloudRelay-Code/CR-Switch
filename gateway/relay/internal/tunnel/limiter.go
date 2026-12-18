package tunnel

import (
	"sync"
	"time"
)

// maxBuckets caps how many keys the limiter remembers.
//
// The key is usually a client address, and behind a proxy that address comes
// from X-Forwarded-For, which a caller can invent freely. Without a cap the
// bucket map is an unbounded allocation driven by the caller, and Go's map
// never returns the memory to the system after a burst of deleted entries.
const maxBuckets = 8192

// limiter is a per-address fixed-window counter. It only guards the tunnel
// handshake: a desktop that keeps retrying must not be able to hammer the
// account API, but a legitimate reconnect after a network change still fits well
// inside the allowance.
type limiter struct {
	mu      sync.Mutex
	max     int
	window  time.Duration
	buckets map[string]*bucket
	lastGC  time.Time
}

type bucket struct {
	start time.Time
	count int
}

// newLimiter allows max events per window for each address.
func newLimiter(max int, window time.Duration) *limiter {
	return &limiter{
		max:     max,
		window:  window,
		buckets: map[string]*bucket{},
	}
}

// allow records one attempt for key and reports whether it fits the window.
func (l *limiter) allow(key string, now time.Time) bool {
	l.mu.Lock()
	defer l.mu.Unlock()
	if now.Sub(l.lastGC) > l.window {
		l.gc(now)
		l.lastGC = now
	}
	entry := l.buckets[key]
	if entry == nil || now.Sub(entry.start) >= l.window {
		l.makeRoom(now)
		l.buckets[key] = &bucket{start: now, count: 1}
		return true
	}
	if entry.count >= l.max {
		return false
	}
	entry.count++
	return true
}

// makeRoom keeps the bucket map under maxBuckets before a new key is inserted.
// Expired buckets are dropped first; if the map is still full the oldest live
// bucket makes way. Evicting the oldest rather than refusing the new key matters:
// refusing would let one caller lock everybody else out by flooding the map with
// invented addresses, while the global handshake limiter is what actually bounds
// a flood.
func (l *limiter) makeRoom(now time.Time) {
	if len(l.buckets) < maxBuckets {
		return
	}
	l.gc(now)
	if len(l.buckets) < maxBuckets {
		return
	}
	var oldestKey string
	var oldest time.Time
	found := false
	for key, entry := range l.buckets {
		if !found || entry.start.Before(oldest) {
			oldestKey, oldest, found = key, entry.start, true
		}
	}
	delete(l.buckets, oldestKey)
}

// gc drops buckets whose window has passed so the map does not grow without
// bound as addresses come and go.
func (l *limiter) gc(now time.Time) {
	for key, entry := range l.buckets {
		if now.Sub(entry.start) >= l.window {
			delete(l.buckets, key)
		}
	}
}
