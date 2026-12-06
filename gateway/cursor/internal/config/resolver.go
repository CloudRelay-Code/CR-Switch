package config

import (
	"net/url"
	"slices"
	"strings"
	"sync"
	"time"

	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/modelchannel"
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/routing"
)

type BalanceSample struct {
	Currency        string
	Remaining       *float64
	WindowRemaining *float64
	Until           time.Time
}

type Slot struct {
	Balance *BalanceSample `json:"-"`
	ID      string         `json:"id"`
	Key     string         `json:"key"`
}

// A published route authorizes its slots for one public model.
type Route struct {
	ID                        string                  `json:"id"`
	Model                     string                  `json:"model"`
	Protocol                  string                  `json:"protocol"`
	BaseURL                   string                  `json:"baseUrl"`
	UpstreamModel             string                  `json:"upstreamModel"`
	Slots                     []Slot                  `json:"slots"`
	Enabled                   bool                    `json:"enabled"`
	Concurrency               int                     `json:"concurrency,omitempty"`
	AnthropicAuthMode         string                  `json:"anthropicAuthMode,omitempty"`
	Metrics                   *routing.CandidateInput `json:"metrics,omitempty"`
	QuotaRemainingBasisPoints *int                    `json:"quotaRemainingBasisPoints,omitempty"`
}

type Snapshot struct {
	Revision          int64          `json:"revision"`
	Routes            []Route        `json:"routes"`
	Policy            routing.Policy `json:"policy"`
	StreamIdleTimeout time.Duration  `json:"-"`
	SessionHashKey    []byte         `json:"-"`
}

type Candidate struct {
	Route    Route
	Slot     Slot
	Revision int64
}

// ID identifies a provider/slot pair without exposing any credential material.
func (c Candidate) ID() string { return url.PathEscape(c.Route.ID) + "/" + url.PathEscape(c.Slot.ID) }

func (r Route) Group() string {
	switch strings.ToLower(strings.TrimSpace(r.Protocol)) {
	case "chat", "openai_chat", "chat_completions":
		return modelchannel.ProtocolGroupChatCompletions
	case "chat_completions_compat":
		return modelchannel.ProtocolGroupChatCompletionsCompat
	case "openai_responses", "responses":
		return modelchannel.ProtocolGroupResponses
	case "anthropic_messages", "messages":
		return modelchannel.ProtocolGroupAnthropicMessages
	case "gemini", "gemini_native":
		return modelchannel.ProtocolGroupGeminiNative
	}
	return ""
}
func (r Route) Provider() string {
	switch r.Group() {
	case modelchannel.ProtocolGroupChatCompletions, modelchannel.ProtocolGroupChatCompletionsCompat, modelchannel.ProtocolGroupResponses:
		return "openai"
	case modelchannel.ProtocolGroupAnthropicMessages:
		return "anthropic"
	case modelchannel.ProtocolGroupGeminiNative:
		return "gemini"
	}
	return ""
}
func (r Route) Accepts(entry string) bool {
	group := r.Group()
	switch entry {
	case "chat":
		return group != ""
	case "responses":
		return group == modelchannel.ProtocolGroupResponses
	case "messages":
		return group == modelchannel.ProtocolGroupAnthropicMessages
	}
	return false
}

type Resolver struct {
	mu               sync.Mutex
	selectionOffsets map[string]int
	revision         int64
}

// Candidates returns the authorized slot group in published order without consuming a cursor.
func Candidates(snapshot Snapshot, modelID, entry string) []Candidate {
	var authorized []Route
	for _, r := range snapshot.Routes {
		if r.Enabled && r.Model == modelID && r.Accepts(entry) {
			authorized = append(authorized, r)
		}
	}
	matches := modelchannel.ResolveAdapterIndexes(authorized, modelID, func(r Route) string { return r.Model }, func(r Route) string { return r.Model })
	return expandAdapterKeyPools(authorized, matches, snapshot.Revision)
}

// Order rotates eligible slots only. Entries sharing the same published provider
// group share a cursor. Ineligible slots remain in the decision with their reasons.
func (resolver *Resolver) Order(channels []Candidate, eligible map[string]bool, preview bool) []Candidate {
	if len(channels) == 0 {
		return nil
	}
	group := make([]string, 0, len(channels)+1)
	group = append(group, channels[0].Route.Model)
	var active, unavailable []Candidate
	for _, channel := range channels {
		id := channel.ID()
		group = append(group, id)
		if eligible == nil || eligible[id] {
			active = append(active, channel)
		} else {
			unavailable = append(unavailable, channel)
		}
	}
	if len(active) == 0 {
		return unavailable
	}
	key := strings.Join(group, "\x00")
	revision := channels[0].Revision
	resolver.mu.Lock()
	defer resolver.mu.Unlock()
	if resolver.selectionOffsets == nil || revision > resolver.revision {
		resolver.selectionOffsets = make(map[string]int)
		resolver.revision = revision
	}
	offset := 0
	if revision >= resolver.revision {
		offset = resolver.selectionOffsets[key] % len(active)
		if !preview {
			resolver.selectionOffsets[key] = (offset + 1) % len(active)
		}
	}
	return slices.Concat(active[offset:], active[:offset], unavailable)
}

func expandAdapterKeyPools(routes []Route, matches []int, revision int64) []Candidate {
	var candidates []Candidate
	seenIDs := map[string]bool{}
	for _, index := range matches {
		r := routes[index]
		seenKeys := map[string]bool{}
		for _, slot := range r.Slots {
			slot.Key = strings.TrimSpace(slot.Key)
			c := Candidate{Route: r, Slot: slot, Revision: revision}
			id := c.ID()
			if r.ID == "" || slot.ID == "" || slot.Key == "" || seenKeys[slot.Key] || seenIDs[id] {
				continue
			}
			seenKeys[slot.Key] = true
			seenIDs[id] = true
			candidates = append(candidates, c)
		}
	}
	return candidates
}
