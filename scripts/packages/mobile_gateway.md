# 手机控制的网关分发与验收

「新版 → 手机控制」首次由用户开启。开关只对本机的当前账号生效。
有控制台授权时，手机登录相同的云驿账号即可发现电脑。没有登录入口的旧客户端可在 CR-Code 内扫描一次性配对码。
从页面退出后，会话继续由桌面进程管理。关闭开关、切换账号或退出程序会停止相应网关。
解除配对会撤销那台手机的设备身份。仍能登录同一账号的人可以重新发起配对。

## 准备独立更新

CR-Switch 安装包继续排除网关。桌面更新与手机 APK 的发布流程保持原样。
首次对用户开放前，先发布兼容的网关清单和支持同账号配对的手机版本。

1. 在共用构建机上按 CR-Code 源码版本生成 Windows x64、macOS 通用和 Linux x64 的正式网关。
   每个输入目录只需包含对应平台的 `cr-code.exe` 或 `cr-code`，以及同一版本的 `LICENSE` 和 `NOTICE.md`。
   核对网关版本、平台架构、桥接进程 PID、配对协议及数据库向后兼容性。macOS 文件先完成代码签名。
2. 在 CR-Switch 仓库根目录用现有 Tauri 签名环境运行以下命令。版本号使用网关版本，输出目录使用新路径。
   阶段脚本仅生成文件，并使用 CR-Switch 发行公钥验签。

   ```sh
   python3 scripts/packages/mobile_gateway.py "$VERSION" "$STAGE" \
     --target windows-amd64="$WIN" \
     --target macos-universal="$MAC" \
     --target linux-amd64="$LINUX"
   ```

3. 按共用发布流程取得发布授权后，先将 `$STAGE/cr-code/releases/v$VERSION/` 中的 ZIP 按原路径写入 R2。
   从公网取回并核对大小与 SHA-256，确认各平台能启动。发布新版本时不要覆盖同版本文件。
   最后切换 `cr-code/latest/gateway-v1.json`，清单设置为重新验证缓存。保留手机端的 `update.json` 和 `cr-code-update.json`。
   确认韩国镜像和 R2 的清单与签名产物一致。镜像不可达时客户端直接读 R2。

## 验收

- 全新配置开启手机控制，确认后台下载网关并显示电脑名。同账号的 Android 登录后自动找到电脑。
  用不同账号检查隔离，手动扫码时确认下载码和配对码不会同时出现。配对码有效期 90 秒。
- 运行期间每 6 小时检查一次。新版本先保存到独立目录，下次启动网关时优先尝试新版。
  只有描述文件、进程身份和健康检查通过，才切换当前版本。启动失败会尝试上一个已验证版本。
  网络断开或验签失败时保留原版本。开启中的会话不会因后台更新被主动重启。
- 账号数据位于应用本地数据目录的 `mobile-control/cr-code/account-<id>/`，运行文件位于同级的 `runtime/`。
  不清理旧网关、旧 SQLite 或独立运行的 CR-Code。调试构建可用绝对路径环境变量 `CR_CODE_GATEWAY_BIN` 指向测试网关。
- 在构建机运行 `python3 -B scripts/packages/test_mobile_gateway.py` 和 `cargo test --manifest-path src-tauri/Cargo.toml --locked --lib cr_code_pairing`。
  设置上述测试网关环境变量后，给 Rust 测试命令追加 `-- --ignored` 以执行真实进程用例。
