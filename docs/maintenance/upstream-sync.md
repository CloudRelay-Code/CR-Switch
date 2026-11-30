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

Fork 的标签按上游基线和下游修订编号，如 `cr-v4.0.45-r1`。应用安装包使用前一次已发行包可升级到的数值版本。发布记录列清基线 SHA、Fork SHA、实际构建架构、签名状态和校验和。首版由用户主动从 CR-Switch Releases 下载。受管工具的版本和 Skills 更新按原流程工作。数据库过新时可打开配置目录备份，查阅 Fork 发布页并退出。
