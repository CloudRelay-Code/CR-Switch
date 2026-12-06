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

type Slot struct {
	ID  string `json:"id"`
	Key string `json:"key"`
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

// Resolve rotates a copy of the published group's candidates. Preview reads the same cursor.
func (resolver *Resolver) Resolve(snapshot Snapshot, modelID, entry string, preview bool) []Candidate {
	var authorized []Route
	for _, r := range snapshot.Routes {
		if r.Enabled && r.Model == modelID && r.Accepts(entry) {
			authorized = append(authorized, r)
		}
	}
	// Filter before resolving so only exact public aliases can select a published group.
	matches := modelchannel.ResolveAdapterIndexes(authorized, modelID, func(r Route) string { return r.Model }, func(r Route) string { return r.Model })
	candidates := expandAdapterKeyPools(authorized, matches, snapshot.Revision)
	if len(candidates) == 0 {
		return nil
	}
	resolver.mu.Lock()
	defer resolver.mu.Unlock()
	if resolver.selectionOffsets == nil || snapshot.Revision > resolver.revision {
		resolver.selectionOffsets = make(map[string]int)
		resolver.revision = snapshot.Revision
	}
	key := modelID + "\x00" + entry
	offset := 0
	if snapshot.Revision >= resolver.revision {
		offset = resolver.selectionOffsets[key] % len(candidates)
		if !preview {
			resolver.selectionOffsets[key] = (offset + 1) % len(candidates)
		}
	}
	return slices.Concat(candidates[offset:], candidates[:offset])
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
