# 更新摘要（应用内弹窗）

用户升级后第一次打开 CR-Switch，会弹一个窗口，列出从上次看过的版本到当前版本之间每一版的几条摘要。数据就是这个目录下的文件，构建时打进安装包（`src/lib/whatsNew.ts`），弹窗不联网。

详细内容在 Fork 的 `docs/release-notes/`。每个发行版本配套英文、简中和日文说明，繁中界面的详情链接使用简中说明。弹窗中的“全部更新”打开 Fork 的 `CHANGELOG.md`。

## 每个版本一个文件

文件名是版本号，例如 `4.0.2.json`：

```json
{
  "version": "4.0.2",
  "items": [
    {
      "type": "new",
      "zh": "OpenCode 可以选择思考档位",
      "zh-TW": "OpenCode 可以選擇思考檔位",
      "en": "OpenCode can now pick a thinking level",
      "ja": "OpenCode で思考レベルを選べるように"
    }
  ]
}
```

- `type`：`new`（新增）、`fix`（修复）、`improve`（改进）。
- 每版最多 4 条，每条一句话：中文、繁中不超过 40 字，日文不超过 50 字，英文不超过 100 个字符。四种语言都要写。
- 写用户能感知到的变化，按影响大小排序。从中文发布说明里挑最重要的几条，不要照搬原文。
- `"items": []` 表示这一版不弹窗，适合纯构建、CI 之类的版本。文件仍然要有。

规则由 `tests/config/whatsNewEntries.test.ts` 检查。

## 什么时候写

发布候选提交需同时包含该安装版本的摘要和三语说明。Fork 的 `CR-Switch policy` 会检查已提交摘要的格式和详情链接。打包与发布步骤见[上游同步维护指南](../../docs/maintenance/upstream-sync.md#平台发布)。
