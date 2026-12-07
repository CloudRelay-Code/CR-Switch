package tunnel

import (
	"sync"
	"time"
)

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
		l.buckets[key] = &bucket{start: now, count: 1}
		return true
	}
	if entry.count >= l.max {
		return false
	}
	entry.count++
	return true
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
