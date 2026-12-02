# CR-Switch 上游同步

CR-Switch 的发布页在本 Fork 的 Releases。上游基线记录在 `docs/maintenance/upstream-main.sha`，每次合并都保留对应的 Git 提交。 [CR-Switch Releases](https://github.com/CloudRelay-Code/CR-Switch/releases) · [CC-Switch 上游](https://github.com/farion1231/cc-switch)

## 准备与合并

1. 完整克隆 Fork，令 `origin` 指向 `CloudRelay-Code/CR-Switch`。首次设置执行 `git remote add upstream https://github.com/farion1231/cc-switch.git`。可在上游仓库订阅 Releases 通知，修复也可直接从 `main` 接入。
2. 在干净的工作树执行 `scripts/sync-upstream.sh start`。脚本从 Fork 的主分支创建独立分支，并合并这一次 fetch 确定的上游 SHA。已有相同候选分支时，请切回该分支续做。上游已集成时，命令会直接返回。
3. 出现冲突用 `git diff --name-only --diff-filter=U` 列出文件，逐项保留上游修复、CR 的产品名称、认证兼容和 Fork 的发布与更新渠道。解决后使用 `git add -- <路径>`、`git merge --continue`。撤销未完成的尝试可用 `git merge --abort`，目标 SHA 仍保存在分支配置。
4. 复核上游增量、候选分支相对 Fork 的差异、候选分支相对本次上游的差异。特别检查新增的 provider、语言、官网与 Key 链接、截图、数据库迁移、工作流、打包身份和应用更新入口。
5. 提交解决这些差异的改动。在同一个同步分支执行 `scripts/sync-upstream.sh record`。脚本验证双方祖先并提交此次的上游 SHA。旧数据读写、预设导入与切换、无广告呈现及应用内更新须有通过的回归记录。

## 提交同步 PR

运行 `git push -u origin "$(git branch --show-current)"` 并向 **CloudRelay-Code/CR-Switch** 的 `main` 开 PR。正文写入脚本给出的三个完整 SHA、冲突处理和测试证据。使用 GitHub 的 **Create a merge commit**。合并前检查最新主分支上是否已有其他同步，必要时建立新的候选重新验证。

Fork 的 `CI gate` 复用上游前后端检查，`CR-Switch policy` 每个 PR 都运行。两项通过后合并。可用 `git merge-base --is-ancestor <目标上游 SHA> <PR 合并 SHA>` 验证结果。准备发布时，使用 `node --experimental-strip-types scripts/check-promotions.ts <发行说明文件>` 检查实际发布正文。人工复核图片和新出现的营销表达。

## 撤回与重新接入

从 Fork 主分支另开修复 PR。确认同步 PR 合并提交的第一父是合并前的 Fork，再用 `git revert -m 1 <PR 合并 SHA>` 撤回并跑检查。文件树和记录会退回，上游 SHA 仍在 Git 历史里。同步脚本遇到这种不一致会停下。要恢复那一批修复，先对撤回提交做 `git revert <撤回提交 SHA>`，或在修复分支补回审查过的内容和正确的 SHA。回归通过后再进行下一次同步。已有数据库迁移的客户端版本应先在备份副本验证兼容性。

## 平台发布

1. 发布前运行 `pnpm release:version 4.0.48`，把示例号换成计划发布的安装版本。命令同步修改 `package.json`、Tauri、Cargo 和锁文件。按现有格式添加 `src/whats-new/<版本>.json` 和三语发行说明，并在说明中写清兼容的旧版。
2. 把版本提交合并到 `main`。**CR-Switch installation packages** 会在版本高于已发布版本时构建 Windows x64/ARM64 的 MSI 和便携压缩包、macOS 通用 DMG 和 ZIP，以及 Linux x64/ARM64 的 AppImage、deb、rpm。五组任务都通过后，流水线签署更新文件、生成 `latest.json` 和 `SHA256SUMS`，核对 GitHub 草稿中每个附件再发布。历史标签 `cr-v4.0.45-r1` 对应安装版本 `4.0.46`。新标签直接使用安装版本，例如 `cr-v4.0.47`。
3. 涉及打包的 PR 和手动运行只生成预览包。手动入口是 `gh workflow run cr-switch-packages.yml -R CloudRelay-Code/CR-Switch --ref <候选分支>`。附件保留 14 天。正式发布的上传步骤失败时，重新运行原任务可以继续同一提交的草稿。

GitHub Actions 使用 `TAURI_SIGNING_PRIVATE_KEY` 和 `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`。应用用 `src-tauri/tauri.conf.json` 里的公钥验证安装包和签名中的版本。后续发布沿用同一对密钥，维护者应保管私钥和密码备份。更新签名用于应用验包，平台代码签名和公证使用各平台自己的证书。

从 `4.0.46` 或更早的 CR-Switch 首次升级时，到发布页手动下载安装包。装好新版后，应用会后台检查更新，用户可在「设置 → 关于」安装新版。Windows 便携包会提供发布页下载入口。Linux 的 deb 和 rpm 安装时可由系统请求授权。
