# Third-party notices

## Cursor BYOK

CRS includes and adapts portions of Cursor BYOK at commit `84d292ebe4e9d0d2fc364c8445cd6d71f34cb84a`. The per-file record identifies each upstream Git blob, its destination, the changes and the retained checks. [Cursor BYOK source](https://github.com/Sakana-yuyu/cursor-byok/tree/84d292ebe4e9d0d2fc364c8445cd6d71f34cb84a) · [File and test provenance](docs/plans/2026-12-07-cursor-byok-provenance.tsv)

| Cursor BYOK source | CRS destination | Material |
| --- | --- | --- |
| `internal/modelchannel/` | `gateway/cursor/internal/modelchannel/` | Channel identity, transport planning, authentication and tests |
| `internal/modelcontext/` | `gateway/cursor/internal/modelcontext/` | Complete embedded model catalog, context budgets, thinking levels and tests |
| `internal/routing/` | `gateway/cursor/internal/routing/` | Candidate ranking, policy, metrics snapshots, usage windows and tests |
| `internal/historymetrics/` | `gateway/cursor/internal/historymetrics/` | Usage events, aggregation, reporting, prices and tests |
| `internal/controlcenter/support.go` | `gateway/cursor/internal/controlcenter/support.go` | Coded errors and cursor utilities |
| `internal/backend/server/config/{resolver,api_key_pool_test,routing_metrics,routing_metrics_test}.go` | `gateway/cursor/internal/config/`, `gateway/cursor/internal/externalapi/handler_routing_test.go` and `gateway/cursor/internal/server/http_test.go` | Key-pool expansion, eligibility, routing metric inputs and HTTP checks |
| Selected files in `internal/backend/agent/model/` | `gateway/cursor/internal/model/` and `gateway/cursor/internal/externalapi/` | Router, key lanes, cooldown, session affinity, replay limits, public protocol conversion, streaming, tool schemas and their tests |
| `internal/backend/externalapi/{handler,handler_test}.go` | `gateway/cursor/internal/externalapi/{handler,stream,handler_routing_test}.go` | Public model list, upstream requests, headers, protocol checks and streaming |
| `internal/client/{model_catalog,auto_match_context,model_probe,model_adapter_benchmark,metadata_cache}.go` and related tests | `gateway/cursor/internal/catalog/`, `gateway/cursor/internal/externalapi/probe_stream.go` and `gateway/cursor/cmd/crs-cursor/probe.go` | Provider catalog, model matching, probe metrics, cache isolation and tests |
| `frontend/src/composables/useModelProbe.js` and `frontend/src/state/appState.js` | `src/components/cursor/CursorModelTools.tsx`, `src/lib/api/cursorTools.ts` and `src-tauri/src/services/cursor_tools.rs` | Probe batches, cancellation and availability behavior adapted to React and Tauri |
| `internal/configprofile/{store,store_test,import_test,apply_test}.go` and `internal/runtime/local_runtime.go` | `gateway/cursor/internal/configprofile/{preview,preview_test}.go` | Legacy archive envelope, adapter fields, sanitization, preview, import and differences |
| `internal/client/{routing_metrics,routing_metrics_test}.go` | `gateway/cursor/internal/config/routing_metrics.go` and `gateway/cursor/internal/server/balance.go` | Mapping balance and quota windows into routing eligibility |
| `internal/client/{provider_balance,provider_balance_named,provider_balance_coding_plan,provider_balance_coding_plan_test}.go` | `gateway/cursor/internal/balance/{types,provider_balance_named,provider_balance_coding_plan,provider_balance_coding_plan_test}.go` | Balance types, named provider endpoints, coding-plan quota parsers and original parser tests |

```text
MIT License

Copyright (c) 2026 leookun

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## Oh My Pi

Cursor BYOK credits Oh My Pi for its provider usage-window vocabulary, provider diagnostics, cooldown and availability behavior, and protocol compatibility patterns. CRS retains those patterns in the gateway’s channel, routing, model health and balance code. [Cursor BYOK attribution](https://github.com/Sakana-yuyu/cursor-byok/blob/84d292ebe4e9d0d2fc364c8445cd6d71f34cb84a/THIRD_PARTY_NOTICES.md)

Oh My Pi identifies provider usage windows in `packages/ai/src/usage.ts` at revision `72000acfeb902e21816252699482887f34d1a5a4`. [can1357/oh-my-pi source](https://github.com/can1357/oh-my-pi/blob/72000acfeb902e21816252699482887f34d1a5a4/packages/ai/src/usage.ts)

```text
Copyright (c) 2025 Mario Zechner
Copyright (c) 2025-2026 Can Bölük

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```
