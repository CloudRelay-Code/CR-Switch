package model

import (
	"testing"
	"time"
)

func TestChannelHealthStaleSuccessDoesNotClearNewerFailure(t *testing.T) {
	channel := "channel-a"
	router := &healthRegistry{}
	observed := router.channelHealthVersion(channel)
	router.recordChannelFailure(channel, &HTTPStatusError{StatusCode: 429})
	router.clearChannelFailure(channel, observed)

	router.healthMu.Lock()
	_, exists := router.healthByChannel[channel]
	router.healthMu.Unlock()
	if !exists {
		t.Fatal("stale success cleared a newer channel failure")
	}
}

func TestChannelHealthRetainsLaterDeadlineAcrossConcurrentFailures(t *testing.T) {
	channel := "channel-a"
	router := &healthRegistry{}
	router.recordChannelFailure(channel, &HTTPStatusError{StatusCode: 401})
	router.healthMu.Lock()
	longDeadline := router.healthByChannel[channel].cooldownUntil
	router.healthMu.Unlock()

	router.recordChannelFailure(channel, &HTTPStatusError{StatusCode: 503})
	router.healthMu.Lock()
	retainedDeadline := router.healthByChannel[channel].cooldownUntil
	router.healthMu.Unlock()
	if retainedDeadline.Before(longDeadline) {
		t.Fatalf("short failure shortened cooldown from %s to %s", longDeadline, retainedDeadline)
	}

	observed := router.channelHealthVersion(channel)
	router.clearChannelFailure(channel, observed)
	router.healthMu.Lock()
	_, exists := router.healthByChannel[channel]
	router.healthMu.Unlock()
	if exists {
		t.Fatal("success that observed the current failure did not clear cooldown")
	}
}

func cooldownRemaining(t *testing.T, router *healthRegistry, channel string) time.Duration {
	t.Helper()
	router.healthMu.Lock()
	defer router.healthMu.Unlock()
	entry, ok := router.healthByChannel[channel]
	if !ok {
		return 0
	}
	if remaining := time.Until(entry.cooldownUntil); remaining > 0 {
		return remaining
	}
	return 0
}

func TestQuotaExhaustedCooldownLongerThanAuthFailure(t *testing.T) {
	channel := "channel-a"
	router := &healthRegistry{}
	router.recordChannelFailure(channel, &HTTPStatusError{StatusCode: 402})
	quota := cooldownRemaining(t, router, channel)
	if quota < channelFailureQuotaCooldown-2*time.Second || quota > channelFailureQuotaCooldown+2*time.Second {
		t.Fatalf("402 cooldown = %s, want ~%s", quota, channelFailureQuotaCooldown)
	}

	other := "channel-b"
	router.recordChannelFailure(other, &HTTPStatusError{StatusCode: 401})
	auth := cooldownRemaining(t, router, other)
	if auth < 9*time.Minute || auth > 11*time.Minute {
		t.Fatalf("401 cooldown = %s, want ~10m", auth)
	}
}

func TestSuccessClearsFailureCount(t *testing.T) {
	channel := "channel-a"
	router := &healthRegistry{}
	router.recordChannelFailure(channel, &HTTPStatusError{StatusCode: 429})
	router.recordChannelFailure(channel, &HTTPStatusError{StatusCode: 429})
	observed := router.channelHealthVersion(channel)
	router.clearChannelFailure(channel, observed)
	router.healthMu.Lock()
	_, exists := router.healthByChannel[channel]
	router.healthMu.Unlock()
	if exists {
		t.Fatal("success did not clear failure state")
	}
	// 清零后的下一次失败应从退避序列起点开始
	router.recordChannelFailure(channel, &HTTPStatusError{StatusCode: 429})
	if got := cooldownRemaining(t, router, channel); got < 58*time.Second || got > 62*time.Second {
		t.Fatalf("cooldown after reset = %s, want ~1m", got)
	}
}

func TestNonCooldownFailureDoesNotBlockLaterCooldown(t *testing.T) {
	channel := "channel-a"
	router := &healthRegistry{}
	// 400 永久错误不产生冷却
	router.recordChannelFailure(channel, &HTTPStatusError{StatusCode: 400})
	if got := cooldownRemaining(t, router, channel); got != 0 {
		t.Fatalf("400 error produced cooldown %s, want 0", got)
	}
	// 随后的 429 正常产生指数退避冷却
	router.recordChannelFailure(channel, &HTTPStatusError{StatusCode: 429})
	if got := cooldownRemaining(t, router, channel); got < 58*time.Second || got > 62*time.Second {
		t.Fatalf("429 cooldown after non-cooldown failure = %s, want ~1m", got)
	}
}
