package catalog

import (
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/modelcontext"
	"strings"
)

type Selection struct {
	ID               string `json:"id"`
	ConfiguredWindow int    `json:"configuredWindow,omitempty"`
}

// ContextInfo keeps the user's ceiling and the separately reported supplier limits.
type ContextInfo struct {
	ID               string `json:"id"`
	Source           string `json:"source"`
	ConfiguredWindow int    `json:"configuredWindow"`
	EffectiveWindow  int    `json:"effectiveWindow"`
	KnownWindow      int    `json:"knownWindow,omitempty"`
	ReportedWindow   int    `json:"reportedWindow,omitempty"`
	MaxInputTokens   int    `json:"maxInputTokens,omitempty"`
	MaxOutputTokens  int    `json:"maxOutputTokens,omitempty"`
}

func matchedContext(configured, known int) int {
	if known > 0 && (configured <= 0 || known < configured) {
		return known
	}
	return configured
}

func Match(selection Selection, items []ModelCatalogItem) ContextInfo {
	result := ContextInfo{ID: selection.ID, ConfiguredWindow: selection.ConfiguredWindow, Source: "unknown"}
	if cap := modelcontext.Capabilities(selection.ID); cap != nil && cap.ContextWindowTokens > 0 {
		result.KnownWindow = cap.ContextWindowTokens
		result.MaxOutputTokens = cap.MaxOutputTokens
		result.Source = cap.Source
	} else if item, ok := matchModelCatalogItem(items, selection.ID); ok {
		result.KnownWindow = item.ContextWindowTokens
		result.ReportedWindow = item.ReportedContextWindowTokens
		result.MaxInputTokens = item.MaxInputTokens
		result.MaxOutputTokens = item.MaxOutputTokens
		result.Source = "provider"
	} else if ambiguousAlias(items, selection.ID) {
		result.Source = "ambiguous"
	}
	result.EffectiveWindow = matchedContext(selection.ConfiguredWindow, result.KnownWindow)
	return result
}

func ambiguousAlias(items []ModelCatalogItem, id string) bool {
	id = normalizeModelIDForMatch(id)
	var exact, aliases int
	for _, item := range items {
		candidate := normalizeModelIDForMatch(item.ID)
		if candidate == id {
			exact++
		}
		if !strings.Contains(id, "/") && candidate[strings.LastIndex(candidate, "/")+1:] == id {
			aliases++
		}
	}
	return exact > 1 || (exact == 0 && aliases > 1)
}

// normalizeModelIDForMatch preserves provider namespaces for exact matching.
func normalizeModelIDForMatch(modelID string) string {
	return strings.TrimPrefix(strings.ToLower(strings.TrimSpace(modelID)), "models/")
}

// matchModelCatalogItem prefers the complete provider ID. Only an unqualified
// request may use a basename alias, and only when exactly one item owns it.
func matchModelCatalogItem(items []ModelCatalogItem, modelID string) (ModelCatalogItem, bool) {
	id := normalizeModelIDForMatch(modelID)
	if id == "" {
		return ModelCatalogItem{}, false
	}
	var exact, alias *ModelCatalogItem
	ambiguousExact, ambiguousAlias := false, false
	for i := range items {
		candidate := normalizeModelIDForMatch(items[i].ID)
		if candidate == id {
			if exact != nil {
				ambiguousExact = true
			}
			exact = &items[i]
		}
		basename := candidate[strings.LastIndex(candidate, "/")+1:]
		if basename == id {
			if alias != nil {
				ambiguousAlias = true
			}
			alias = &items[i]
		}
	}
	if exact != nil && !ambiguousExact {
		return *exact, true
	}
	if exact == nil && !strings.Contains(id, "/") && alias != nil && !ambiguousAlias {
		return *alias, true
	}
	return ModelCatalogItem{}, false
}
