// Package balance queries a published slot only after the administrator selects it.
package balance

import (
	"context"
	"errors"
	"math"
	"net/http"
	"net/url"
	"strings"
	"time"
)

type Window struct {
	ID                string   `json:"id"`
	UsedFraction      *float64 `json:"usedFraction,omitempty"`
	RemainingFraction *float64 `json:"remainingFraction,omitempty"`
	ResetsAt          string   `json:"resetsAt,omitempty"`
	Status            string   `json:"status"`
}

type Reading struct {
	Status    string   `json:"status"`
	Currency  string   `json:"currency,omitempty"`
	Remaining *float64 `json:"remaining,omitempty"`
	Used      *float64 `json:"used,omitempty"`
	Total     *float64 `json:"total,omitempty"`
	Windows   []Window `json:"windows,omitempty"`
	FetchedAt string   `json:"fetchedAt,omitempty"`
}

var providers = map[string]bool{
	"api.deepseek.com": true, "api.stepfun.com": true, "api.siliconflow.cn": true, "api.siliconflow.com": true,
	"openrouter.ai": true, "api.novita.ai": true, "api.moonshot.cn": true,
	"api.kimi.com": true, "open.bigmodel.cn": true, "api.z.ai": true, "api.minimaxi.com": true, "api.minimax.io": true,
	"zenmux.ai": true,
}

type scopedTransport struct {
	host      string
	transport http.RoundTripper
}

func (t scopedTransport) RoundTrip(r *http.Request) (*http.Response, error) {
	if r.URL.Scheme != "https" || !strings.EqualFold(r.URL.Host, t.host) || r.URL.User != nil {
		return nil, errors.New("balance endpoint outside provider origin")
	}
	return t.transport.RoundTrip(r)
}

func Query(ctx context.Context, base, key string, transport http.RoundTripper) Reading {
	u, err := url.Parse(base)
	if err != nil || u.Scheme != "https" || u.User != nil || u.RawQuery != "" || u.Fragment != "" || !providers[strings.ToLower(u.Host)] {
		return Reading{Status: "unsupported"}
	}
	// Origin-based provider matching keeps arbitrary path fragments from selecting another vendor.
	origin := "https://" + strings.ToLower(u.Host)
	if u.Hostname() == "api.kimi.com" {
		if u.Path != "/coding" && !strings.HasPrefix(u.Path, "/coding/") {
			return Reading{Status: "unsupported"}
		}
		origin += "/coding"
	}
	if transport == nil {
		transport = http.DefaultTransport
	}
	client := &http.Client{Transport: scopedTransport{u.Host, transport}, Timeout: 20 * time.Second, CheckRedirect: func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse }}
	sample, matched := queryNamedProviderBalance(ctx, client, origin, key, "")
	if !matched {
		sample, matched = queryCodingPlanBalance(ctx, client, origin, key, "")
	}
	if !matched {
		return Reading{Status: "unsupported"}
	}
	if !sample.Supported {
		return Reading{Status: "unavailable"}
	}
	switch sample.Currency {
	case "USD", "CNY", "%":
	default:
		return Reading{Status: "unavailable"}
	}
	for _, n := range []*float64{sample.Total, sample.Used, sample.Remaining} {
		if n != nil && (math.IsInf(*n, 0) || math.IsNaN(*n)) {
			return Reading{Status: "unavailable"}
		}
	}
	r := Reading{Status: "available", Currency: sample.Currency, Remaining: sample.Remaining, Used: sample.Used, Total: sample.Total, FetchedAt: time.Now().UTC().Format(time.RFC3339)}
	for _, w := range sample.Windows {
		window := Window{ID: w.ID, UsedFraction: w.UsedFraction, RemainingFraction: w.RemainingFraction, Status: w.Status}
		if t, err := time.Parse(time.RFC3339, w.ResetsAt); err == nil {
			window.ResetsAt = t.UTC().Format(time.RFC3339)
		}
		r.Windows = append(r.Windows, window)
	}
	return r
}
