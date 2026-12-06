package model

import (
	"net/http"
	"strconv"
	"strings"
	"time"
)

type HTTPStatusError struct {
	StatusCode int
	Headers    http.Header
}

func (e *HTTPStatusError) Error() string { return http.StatusText(e.StatusCode) }
func (e *HTTPStatusError) RetryAfter() time.Duration {
	if e == nil {
		return 0
	}
	return ParseRetryAfterHeader(e.Headers)
}

func ParseRetryAfterHeader(h http.Header) time.Duration {
	if h == nil {
		return 0
	}
	if ms := strings.TrimSpace(h.Get("retry-after-ms")); ms != "" {
		if milliseconds, err := strconv.Atoi(ms); err == nil && milliseconds > 0 {
			return time.Duration(milliseconds) * time.Millisecond
		}
	}
	raw := strings.TrimSpace(h.Get("Retry-After"))
	if raw == "" {
		return 0
	}
	if seconds, err := strconv.Atoi(raw); err == nil {
		if seconds <= 0 {
			return 0
		}
		return time.Duration(seconds) * time.Second
	}
	if when, err := http.ParseTime(raw); err == nil {
		if delta := time.Until(when); delta > 0 {
			return delta
		}
	}
	return 0
}
