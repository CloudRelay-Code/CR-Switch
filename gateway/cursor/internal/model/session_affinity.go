package model

import (
	"strings"
	"sync"
	"time"
)

// sessionAffinityTTL 是粘性的保持窗口：超过该时长未复用即视为缓存已冷
// （Anthropic ephemeral 缓存 5 分钟过期，OpenAI 前缀缓存更短），不再粘滞。
const sessionAffinityTTL = 5 * time.Minute

// sessionAffinityEntry 记录一个（会话, 模型）维度的粘性目标。
type sessionAffinityEntry struct {
	// fingerprint 是粘性渠道的配置指纹（channelConfigurationFingerprint）。
	fingerprint string
	// updatedAt 是最近一次成功复用/建立粘性的时间，用于 TTL 判定与惰性清理。
	updatedAt time.Time
}

// sessionAffinity 维护会话维度的粘性映射。零值可用。
type sessionAffinity struct {
	mu    sync.Mutex
	byKey map[string]sessionAffinityEntry
}

// sessionAffinityKey 返回粘性键（会话 + 模型维度）；会话为空时返回空串，
// 调用方据此跳过粘性。
func sessionAffinityKey(conversationID, modelID string) string {
	conversationID = strings.TrimSpace(conversationID)
	if conversationID == "" {
		return ""
	}
	return conversationID + "\x00" + strings.TrimSpace(modelID)
}

// fingerprintOf 返回粘性目标指纹；目标已失效（TTL 过期）时返回空串并顺手
// 清理条目。
func (a *sessionAffinity) fingerprintOf(key string, now time.Time) string {
	if a == nil || key == "" {
		return ""
	}
	a.mu.Lock()
	defer a.mu.Unlock()
	entry, ok := a.byKey[key]
	if !ok {
		return ""
	}
	if now.Sub(entry.updatedAt) > sessionAffinityTTL {
		delete(a.byKey, key)
		return ""
	}
	return entry.fingerprint
}

// record 建立或刷新粘性。写入时顺带做惰性过期清理，避免 map 随历史会话
// 无界增长（条目量级 = 活跃会话数，遍历代价可忽略）。
func (a *sessionAffinity) record(key, fingerprint string, now time.Time) {
	if a == nil || key == "" || fingerprint == "" {
		return
	}
	a.mu.Lock()
	defer a.mu.Unlock()
	if a.byKey == nil {
		a.byKey = make(map[string]sessionAffinityEntry)
	}
	for existingKey, entry := range a.byKey {
		if now.Sub(entry.updatedAt) > sessionAffinityTTL {
			delete(a.byKey, existingKey)
		}
	}
	a.byKey[key] = sessionAffinityEntry{fingerprint: fingerprint, updatedAt: now}
}

// dropFingerprint 清除所有指向该渠道指纹的粘性（渠道失败时调用：失败的
// 渠道不应继续吸住新会话轮次）。密钥池克隆渠道的指纹含 APIKey，只会清除
// 粘在该渠道上的会话，不影响同池其他密钥的粘性。
func (a *sessionAffinity) dropFingerprint(fingerprint string) {
	if a == nil || fingerprint == "" {
		return
	}
	a.mu.Lock()
	defer a.mu.Unlock()
	for key, entry := range a.byKey {
		if entry.fingerprint == fingerprint {
			delete(a.byKey, key)
		}
	}
}
