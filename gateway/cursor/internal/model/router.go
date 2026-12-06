package model

import (
	"context"
	"errors"
	"net/http"
	"strconv"
	"sync"
	"time"

	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/config"
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/routing"
)

type Router struct {
	resolver       config.Resolver
	health         healthRegistry
	lanes          keyLanes
	affinity       sessionAffinity
	samplesMu      sync.Mutex
	samples        map[string][]sample
	sampleRevision int64
}

type sample struct {
	success bool
	ttft    int64
}

type Plan struct {
	Decision   routing.Decision
	Policy     routing.Policy
	Candidates []config.Candidate
	sessionKey string
}

// Outcome only describes a single provider call. The HTTP boundary owns its body.
type Outcome struct {
	Attempted        bool
	Success          bool
	Committed        bool
	TransportFailure bool
	Status           int
	FailureStatus    int // Explicit semantic error on a 2xx transport.
	Headers          http.Header
	TTFTMS           int64
}

func (o Outcome) retryStatus() int {
	if o.FailureStatus != 0 {
		return o.FailureStatus
	}
	return o.Status
}

func stateKey(c config.Candidate) string { return strconv.FormatInt(c.Revision, 10) + "|" + c.ID() }

const maxAttempts = 6
const retryBudget = 45 * time.Second

// Run holds the slot through the final response write. Skipping a full lane consumes no attempt.
func (router *Router) Run(ctx context.Context, plan Plan, safe bool, send func(config.Candidate) Outcome) error {
	started := time.Now()
	limit := maxAttempts
	if plan.Policy.Enabled {
		limit = 1 + plan.Policy.MaxFailoverAttempts
	}
	count := 0
	for _, channel := range plan.Candidates {
		if err := ctx.Err(); err != nil {
			return err
		}
		if count >= limit || (count > 0 && time.Since(started) >= retryBudget) {
			break
		}
		key := stateKey(channel)
		if router.health.isChannelCoolingDown(key) {
			continue
		}
		release, err := router.lanes.acquire(ctx, key, channel.Route.Concurrency, keyLaneQueueWait)
		if errors.Is(err, ErrKeyLaneBusy) {
			continue
		}
		if err != nil {
			return err
		}
		// A request already in flight could have cooled this slot while we queued.
		if router.health.isChannelCoolingDown(key) {
			release()
			continue
		}
		version := router.health.channelHealthVersion(key)
		var result Outcome
		func() {
			defer release()
			result = send(channel)
			if !result.Attempted || ctx.Err() != nil {
				return
			}
			router.recordSample(channel, result.Success, result.TTFTMS)
			if result.Success {
				router.health.clearChannelFailure(key, version)
				if plan.Policy.SessionAffinity {
					router.affinity.record(plan.sessionKey, key, time.Now())
				}
			} else {
				router.health.recordChannelFailure(key, &HTTPStatusError{StatusCode: result.retryStatus(), Headers: result.Headers})
				router.affinity.dropFingerprint(key)
			}
		}()
		if err := ctx.Err(); err != nil {
			return err
		}
		if !result.Attempted || result.Success {
			return nil
		}
		count++

		if result.Committed || !safe || (!result.TransportFailure && !canFailOver(result.retryStatus())) {
			break
		}
	}
	return nil
}

func canFailOver(status int) bool {
	return isTransientProviderStatus(status) || status == 401 || status == 402 || status == 403 || status == 408
}

func (router *Router) recordSample(c config.Candidate, success bool, ttft int64) {
	router.samplesMu.Lock()
	defer router.samplesMu.Unlock()
	if c.Revision < router.sampleRevision {
		return
	}
	if router.samples == nil || c.Revision > router.sampleRevision {
		router.samples = make(map[string][]sample)
		router.sampleRevision = c.Revision
	}
	key := c.Route.ID + "\x00" + c.Route.Model
	window := router.samples[key]
	if len(window) == 32 {
		copy(window, window[1:])
		window = window[:31]
	}
	router.samples[key] = append(window, sample{success: success, ttft: ttft})
}
