package balance

import "time"

const providerBalancePerRequestTimeout = 15 * time.Second
const providerBalanceMaxBodyBytes = 1 << 20

// ProviderUsageWindow 是单个时间窗口的结构化用量。
// Fraction 字段使用 0-1；金额字段的单位由 Unit 指定。未知值保持 nil，避免把缺失数据误报为 0。
type ProviderUsageWindow struct {
	ID                string   `json:"id"`
	Label             string   `json:"label"`
	Unit              string   `json:"unit"`
	Used              *float64 `json:"used,omitempty"`
	Limit             *float64 `json:"limit,omitempty"`
	Remaining         *float64 `json:"remaining,omitempty"`
	UsedFraction      *float64 `json:"usedFraction,omitempty"`
	RemainingFraction *float64 `json:"remainingFraction,omitempty"`
	ResetsAt          string   `json:"resetsAt,omitempty"`
	Status            string   `json:"status"` // "ok" | "warning" | "exhausted" | "unknown"
}

// ProviderBalance 是统一的余额/额度查询结果，带 JSON 标签供 Wails 前端使用。
type ProviderBalance struct {
	Supported bool                  `json:"supported"`
	Source    string                `json:"source"`             // "openai_billing" | "newapi" | "token_plan" | ...
	Currency  string                `json:"currency"`           // "USD" | "CNY" | "%"
	Unlimited bool                  `json:"unlimited"`          // true 表示不限额度（One/NewAPI 无限令牌哨兵值）
	Total     *float64              `json:"total"`              // 总额度，未知为 nil；不限额时为 nil
	Used      *float64              `json:"used"`               // 已用金额，未知为 nil
	Remaining *float64              `json:"remaining"`          // 剩余额度，未知为 nil；不限额时为 nil
	PlanName  string                `json:"planName,omitempty"` // 套餐名 / Token Plan 窗口摘要
	Windows   []ProviderUsageWindow `json:"windows,omitempty"`
	FetchedAt string                `json:"fetchedAt,omitempty"`
	Message   string                `json:"message"` // 人类可读状态 / 错误信息
	// Transient 标记本次失败是否为瞬时传输失败（网络不可达/超时/读体中断）。
	// true：前端可保留并继续展示上一次成功值（keep-last-good）。
	// false：确定性失败（空 key/鉴权失败/非 2xx/非法 JSON/不支持），前端应清空为不可用。
	// 仅在 Supported=false 时有意义；Supported=true 时恒为 false。
	Transient bool `json:"transient"`
}
