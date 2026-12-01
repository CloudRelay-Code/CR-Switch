# CR-Switch 上游同步

CR-Switch 的发布页在本 Fork 的 Releases。上游基线记录在 `docs/maintenance/upstream-main.sha`，每次合并都保留对应的 Git 提交。 [CR-Switch Releases](https://github.com/CloudRelay-Code/CR-Switch/releases) · [CC-Switch 上游](https://github.com/farion1231/cc-switch)

## 准备与合并

1. 完整克隆 Fork，令 `origin` 指向 `CloudRelay-Code/CR-Switch`。首次设置执行 `git remote add upstream https://github.com/farion1231/cc-switch.git`。可在上游仓库订阅 Releases 通知，修复也可直接从 `main` 接入。
2. 在干净的工作树执行 `scripts/sync-upstream.sh start`。脚本从 Fork 的主分支创建独立分支，并合并这一次 fetch 确定的上游 SHA。已有相同候选分支时，请切回该分支续做。上游已集成时，命令会直接返回。
3. 出现冲突用 `git diff --name-only --diff-filter=U` 列出文件，逐项保留上游修复、CR 的产品名称、认证兼容和手动发布渠道。解决后使用 `git add -- <路径>`、`git merge --continue`。撤销未完成的尝试可用 `git merge --abort`，目标 SHA 仍保存在分支配置。
4. 复核上游增量、候选分支相对 Fork 的差异、候选分支相对本次上游的差异。特别检查新增的 provider、语言、官网与 Key 链接、截图、数据库迁移、工作流、打包身份和应用更新入口。
5. 提交解决这些差异的改动。在同一个同步分支执行 `scripts/sync-upstream.sh record`。脚本验证双方祖先并提交此次的上游 SHA。旧数据读写、预设导入与切换、无广告呈现及手动更新行为须有通过的回归记录。

## 提交同步 PR

运行 `git push -u origin "$(git branch --show-current)"` 并向 **CloudRelay-Code/CR-Switch** 的 `main` 开 PR。正文写入脚本给出的三个完整 SHA、冲突处理和测试证据。使用 GitHub 的 **Create a merge commit**。合并前检查最新主分支上是否已有其他同步，必要时建立新的候选重新验证。

Fork 的 `CI gate` 复用上游前后端检查，`CR-Switch policy` 每个 PR 都运行。两项通过后合并。可用 `git merge-base --is-ancestor <目标上游 SHA> <PR 合并 SHA>` 验证结果。准备发布时，使用 `node --experimental-strip-types scripts/check-promotions.ts <发行说明文件>` 检查实际发布正文。人工复核图片和新出现的营销表达。

## 撤回与重新接入

从 Fork 主分支另开修复 PR。确认同步 PR 合并提交的第一父是合并前的 Fork，再用 `git revert -m 1 <PR 合并 SHA>` 撤回并跑检查。文件树和记录会退回，上游 SHA 仍在 Git 历史里。同步脚本遇到这种不一致会停下。要恢复那一批修复，先对撤回提交做 `git revert <撤回提交 SHA>`，或在修复分支补回审查过的内容和正确的 SHA。回归通过后再进行下一次同步。已有数据库迁移的客户端版本应先在备份副本验证兼容性。

## 平台发布

1. Fork 标签记录**上游基线和下游修订**，例如 `cr-v4.0.45-r1` 的安装版本是 `4.0.46`。先比较两边最新已发行包的安装版本，再选一个高于两者且可用于 MSI、macOS 和 Linux 的三段数字版本。MSI 要求主、次版本各不超过 255，补丁版本不超过 65535。若上游也发行了 `4.0.46`，且两边最新包都是该版本，下一版可用 `4.0.47`。同步更新 `package.json`、`src-tauri/tauri.conf.json`、`src-tauri/Cargo.toml` 和 `src-tauri/Cargo.lock` 的 `cc-switch` 条目。保留 r1 的 `src/whats-new/4.0.46.json` 及三语详情，上游同号变更记入 `CHANGELOG.md`，在新安装版本下写本次摘要和三语详情。
2. r1 的**旧包升级验收**使用 `scripts/packages/verify.py` 固定下载上游 `v4.0.45` 的 `CC-Switch-v4.0.45-*` 并核对逐文件 SHA-256。发布 r2 时，在现有上游用例旁增加独立的 r1 → r2 验收，从 r1 的 Fork 标签下载 `CR-Switch-v4.0.46-*`。将下载来源、文件名前缀、校验值改为按基线选择，校验值取自已发布的 `SHA256SUMS`。两套旧包分别在干净 runner 安装后升级到同一候选，比较数据、设置、备份摘要。Windows 的旧 MSI 显示名和旧快捷方式须按基线区分，macOS 的旧 Homebrew cask 用例属于上游安装路径。
3. **CR-Switch installation packages** 工作流在目标为 `main` 且涉及此工作流、打包脚本或平台打包配置的 PR 上运行。也可执行 `gh workflow run cr-switch-packages.yml -R CloudRelay-Code/CR-Switch --ref <候选分支或标签>`。记录成功运行的 URL、run ID、attempt 和 checkout 日志中的完整提交 SHA。PR 默认 checkout 临时合并提交，发布前分别对构建提交和拟打标签的主分支提交执行 `gh api repos/CloudRelay-Code/CR-Switch/git/commits/<SHA> --jq .tree.sha`，记录并比较两个 tree SHA。树不一致时在最终候选重跑。
4. 从**同一次成功运行**下载附件。五个平台任务分别上传 `CR-Switch-*` artifact，保留 14 天。用 `gh run download <run-id> -R CloudRelay-Code/CR-Switch --pattern 'CR-Switch-*' --dir <空目录>` 下载，在各子目录执行 `sha256sum --check SHA256SUMS`。核对 Windows 四个包、Linux 六个包和 macOS 通用 DMG、ZIP，共十二个安装包。合并五份清单为一份 `SHA256SUMS`。发行正文写明安装版本、上游基线及 Fork 完整 SHA、已验收的架构、运行链接，以及各任务摘要中的实际签名状态。推送已核验的标签，用 `gh release create <标签> -R CloudRelay-Code/CR-Switch --verify-tag --draft --notes-file <正文文件>` 创建草稿。上传十二个包和校验清单，逐项核对草稿附件名称与 SHA-256 后发布。

首版由用户从 CR-Switch Releases 手动更新。受管工具和 Skills 的更新按原流程工作。数据库版本过新时可打开配置目录备份，查阅 Fork 发布页并退出。
