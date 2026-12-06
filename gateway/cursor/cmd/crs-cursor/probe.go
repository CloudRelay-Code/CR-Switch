package main

import (
	"context"
	"encoding/json"
	"errors"
	"io"
	"net/url"
	"strings"
	"sync"
	"unicode"

	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/catalog"
)

const maxProbeInput = 1 << 20
const maxProbeModels = 128
const maxCatalogModels = 4096

type probeRequest struct {
	catalog.Connection
	Operation    string              `json:"operation"`
	Models       []catalog.Selection `json:"models"`
	ForceRefresh bool                `json:"forceRefresh,omitempty"`
}

func init() { localCommands["probe"] = probe }

func probe(input io.Reader, output io.Writer) error {
	data, err := io.ReadAll(io.LimitReader(input, maxProbeInput+1))
	if err != nil || len(data) > maxProbeInput {
		return errors.New("probe input exceeds limit")
	}
	var request probeRequest
	decoder := json.NewDecoder(strings.NewReader(string(data)))
	decoder.DisallowUnknownFields()
	if decoder.Decode(&request) != nil || decoder.Decode(new(any)) != io.EOF {
		return errors.New("invalid probe input")
	}
	if request.Operation != "match" && request.Operation != "catalog" && request.Operation != "test" {
		return errors.New("unsupported probe operation")
	}
	limit := maxCatalogModels
	if request.Operation == "test" {
		limit = maxProbeModels
	}
	if len(request.Models) > limit || (request.Operation == "test" && len(request.Models) == 0) {
		return errors.New("invalid model count")
	}
	seen := map[string]bool{}
	for _, m := range request.Models {
		if !validProbeModel(m.ID) || (request.APIKey != "" && strings.Contains(m.ID, request.APIKey)) || seen[m.ID] || m.ConfiguredWindow < 0 || m.ConfiguredWindow > 1_000_000_000 {
			return errors.New("invalid model selection")
		}
		seen[m.ID] = true
	}
	if request.Operation != "match" {
		base, err := url.Parse(request.BaseURL)
		if err != nil || !(base.Scheme == "https" || base.Scheme == "http") || base.Host == "" || base.User != nil || base.Fragment != "" || base.RawQuery != "" || request.Provider() == "" || strings.TrimSpace(request.APIKey) == "" || len(request.APIKey) > 32768 {
			return errors.New("invalid supplier connection")
		}
	}
	ctx := context.Background()
	client := catalog.NewClient(nil)
	if request.Operation == "test" {
		results := make([]catalog.ProbeResult, len(request.Models))
		var pool sync.WaitGroup
		jobs := make(chan int)
		for i := 0; i < min(3, len(results)); i++ {
			pool.Go(func() {
				for index := range jobs {
					results[index] = client.Probe(ctx, request.Connection, request.Models[index].ID)
				}
			})
		}
		for index := range results {
			jobs <- index
		}
		close(jobs)
		pool.Wait()
		return json.NewEncoder(output).Encode(map[string]any{"results": results})
	}
	var items []catalog.ModelCatalogItem
	if request.Operation == "catalog" {
		reply, err := client.FetchModelCatalog(ctx, catalog.ModelCatalogRequest{Type: request.Provider(), BaseURL: request.BaseURL, APIKey: request.APIKey, AnthropicAuthMode: "auto", ForceRefresh: request.ForceRefresh})
		if err != nil {
			var cause *catalog.CatalogError
			reply := map[string]any{"error": "catalog_failed"}
			if errors.As(err, &cause) && cause.Status >= 400 {
				reply["status"] = cause.Status
			}
			return json.NewEncoder(output).Encode(reply)
		}
		if len(reply.Models) > maxCatalogModels {
			return json.NewEncoder(output).Encode(map[string]string{"error": "catalog_limit"})
		}
		items = reply.Models
		for _, m := range items {
			if !seen[m.ID] && validProbeModel(m.ID) && !strings.Contains(m.ID, request.APIKey) {
				request.Models = append(request.Models, catalog.Selection{ID: m.ID})
				seen[m.ID] = true
			}
		}
	}
	info := make([]catalog.ContextInfo, 0, len(request.Models))
	for _, selection := range request.Models {
		info = append(info, catalog.Match(selection, items))
	}
	return json.NewEncoder(output).Encode(map[string]any{"models": info})
}

func validProbeModel(id string) bool {
	return id != "" && strings.TrimSpace(id) == id && len(id) <= 512 && strings.IndexFunc(id, unicode.IsControl) < 0
}
