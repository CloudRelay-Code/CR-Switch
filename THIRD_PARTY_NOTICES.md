# Third-party notices

## Cursor BYOK

CRS uses the following files from Cursor BYOK, including the package tests and the embedded `modelcontext/models.json` catalog. [Sakana-yuyu/cursor-byok at 84d292ebe4e9d0d2fc364c8445cd6d71f34cb84a](https://github.com/Sakana-yuyu/cursor-byok/tree/84d292ebe4e9d0d2fc364c8445cd6d71f34cb84a)

| Cursor BYOK path | CRS path |
| --- | --- |
| `internal/modelchannel/` | `gateway/cursor/internal/modelchannel/` |
| `internal/modelcontext/` | `gateway/cursor/internal/modelcontext/` |
| `internal/routing/` | `gateway/cursor/internal/routing/` |
| `internal/historymetrics/` | `gateway/cursor/internal/historymetrics/` |
| `internal/controlcenter/support.go` | `gateway/cursor/internal/controlcenter/support.go` |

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

Cursor BYOK credits Oh My Pi for its provider usage-window vocabulary, provider diagnostics, cooldown and availability behavior, and protocol compatibility patterns. The port uses these patterns in `gateway/cursor/internal/modelchannel/{auth,protocol,transport}.go` and `gateway/cursor/internal/routing/{engine,usage}.go`. [Cursor BYOK attribution](https://github.com/Sakana-yuyu/cursor-byok/blob/84d292ebe4e9d0d2fc364c8445cd6d71f34cb84a/THIRD_PARTY_NOTICES.md)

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
