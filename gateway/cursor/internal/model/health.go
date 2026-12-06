package model

import (
	"errors"
	"sync"
	"time"
)

type channelHealth struct {
	cooldownUntil time.Time
	version       uint64
	// failures 记录 rateLimitForgetWindow 内的连续失败次数，用于 429 无
	// Retry-After 时的指数退避；成功清除冷却或遗忘窗口过后从 1 重新计。
	failures      int
	lastFailureAt time.Time
}

func (health channelHealth) expired(now time.Time) bool {
	return !health.cooldownUntil.After(now) && now.Sub(health.lastFailureAt) >= rateLimitForgetWindow
}

const (
	channelFailureCooldownMin   = time.Minute
	channelFailureCooldownMax   = 10 * time.Minute
	channelFailureQuotaCooldown = 15 * time.Minute
	rateLimitForgetWindow       = 30 * time.Minute
	rateLimitCooldownMax        = 30 * time.Minute
	rateLimitBackoffMaxShift    = 5
)

type healthRegistry struct {
	healthMu        sync.Mutex
	healthByChannel map[string]channelHealth
	healthVersion   uint64
}

func (router *healthRegistry) isChannelCoolingDown(key string) bool {
	if router == nil || key == "" {
		return false
	}
	now := time.Now()
	router.healthMu.Lock()
	defer router.healthMu.Unlock()
	health, ok := router.healthByChannel[key]
	if !ok {
		return false
	}
	if health.expired(now) {
		delete(router.healthByChannel, key)
		return false
	}
	return health.cooldownUntil.After(now)
}

func (router *healthRegistry) channelHealthVersion(key string) uint64 {
	if router == nil || key == "" {
		return 0
	}
	router.healthMu.Lock()
	defer router.healthMu.Unlock()
	return router.healthByChannel[key].version
}

func (router *healthRegistry) recordChannelFailure(key string, err error) {
	if router == nil || key == "" || err == nil {
		return
	}
	now := time.Now()
	router.healthMu.Lock()
	if router.healthByChannel == nil {
		router.healthByChannel = make(map[string]channelHealth)
	}
	// 失败计数：遗忘窗口内的连续失败递增；窗口外重新从 1 计。
	// 计数只服务于 429 指数退避，且无论本次是否产生冷却都应更新。
	failures := 1
	if existing, ok := router.healthByChannel[key]; ok && now.Sub(existing.lastFailureAt) < rateLimitForgetWindow {
		failures = existing.failures + 1
	}
	cooldown := channelFailureCooldown(err, failures)
	existing, ok := router.healthByChannel[key]
	if cooldown <= 0 {
		// 不产生冷却的错误（永久 4xx、未知错误）不建健康记录、不动版本号
		// （版本号语义只属于冷却状态），仅把失败计数并入既有记录，供下次
		// 限流退避参考。
		if ok {
			existing.failures = failures
			existing.lastFailureAt = now
			router.healthByChannel[key] = existing
		}
		router.healthMu.Unlock()
		return
	}
	router.healthVersion++
	deadline := now.Add(cooldown)
	if ok && existing.cooldownUntil.After(deadline) {
		deadline = existing.cooldownUntil
	}
	router.healthByChannel[key] = channelHealth{
		cooldownUntil: deadline,
		version:       router.healthVersion,
		failures:      failures,
		lastFailureAt: now,
	}
	router.healthMu.Unlock()
}

func (router *healthRegistry) clearChannelFailure(key string, observedVersion uint64) {
	if router == nil || key == "" {
		return
	}
	router.healthMu.Lock()
	health, ok := router.healthByChannel[key]
	if ok && health.version <= observedVersion {
		delete(router.healthByChannel, key)
	}
	router.healthMu.Unlock()
}

func channelFailureCooldown(err error, consecutiveFailures int) time.Duration {
	status := 0
	var statusErr *HTTPStatusError
	if errors.As(err, &statusErr) && statusErr != nil {
		status = statusErr.StatusCode
	}
	switch status {
	case 401, 403:
		return 10 * time.Minute
	case 402:
		// 余额/配额耗尽：比鉴权错误冷却更久，避免限流期间反复撞计费墙。
		return channelFailureQuotaCooldown
	case 429:
		// 尊重上游 Retry-After 限流信号，钳制到 [1min, 10min]：
		// 下限避免过短冷却在限流期间反复撞墙；上限避免异常大值让渠道长期不可用。
		var retryErr interface{ RetryAfter() time.Duration }
		if errors.As(err, &retryErr) {
			if retryAfter := retryErr.RetryAfter(); retryAfter > 0 {
				if retryAfter < channelFailureCooldownMin {
					return channelFailureCooldownMin
				}
				if retryAfter > channelFailureCooldownMax {
					return channelFailureCooldownMax
				}
				return retryAfter
			}
		}
		// 上游未给 Retry-After：按连续失败次数指数退避（1min 起逐次翻倍、
		// 封顶 rateLimitCooldownMax），避免限流期间固定 1min 反复撞墙。
		shift := consecutiveFailures - 1
		if shift < 0 {
			shift = 0
		}
		if shift > rateLimitBackoffMaxShift {
			shift = rateLimitBackoffMaxShift
		}
		backoff := channelFailureCooldownMin << uint(shift)
		if backoff > rateLimitCooldownMax {
			backoff = rateLimitCooldownMax
		}
		return backoff
	case 500, 502, 503, 504:
		return time.Minute
	default:
		return 0
	}
}
