use anyhow::Context;
use fs2::FileExt;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackendSettings {
    #[serde(rename = "revision", default, skip_serializing_if = "String::is_empty")]
    pub settings_revision: String,
    #[serde(rename = "weixinConnectEnabled", default)]
    pub weixin_connect_enabled: bool,
    #[serde(
        rename = "weixinConnectBaseUrl",
        default = "default_weixin_connect_base_url"
    )]
    pub weixin_connect_base_url: String,
    #[serde(rename = "weixinConnectToken", default)]
    pub weixin_connect_token: String,
    #[serde(rename = "weixinConnectAccountId", default)]
    pub weixin_connect_account_id: String,
    #[serde(rename = "weixinConnectAllowFrom", default)]
    pub weixin_connect_allow_from: String,
    #[serde(rename = "weixinConnectAllowOutboundAttachments", default)]
    pub weixin_connect_allow_outbound_attachments: bool,
    #[serde(rename = "weixinConnectRouteTag", default)]
    pub weixin_connect_route_tag: String,
    #[serde(rename = "weixinConnectWorkDir", default)]
    pub weixin_connect_work_dir: String,
    #[serde(rename = "weixinConnectModel", default)]
    pub weixin_connect_model: String,
    #[serde(rename = "weixinConnectReasoningEffort", default)]
    pub weixin_connect_reasoning_effort: String,
    #[serde(rename = "weixinConnectProjectId", default)]
    pub weixin_connect_project_id: String,
    #[serde(
        rename = "weixinConnectSandbox",
        default = "default_weixin_connect_sandbox"
    )]
    pub weixin_connect_sandbox: String,
    #[serde(rename = "weixinConnectCodexPath", default)]
    pub weixin_connect_codex_path: String,
    /// 扫码绑定的本人（微信 ilink_user_id）：只有本人能在微信里用加加、审批。
    #[serde(rename = "weixinConnectLinkedUserId", default)]
    pub weixin_connect_linked_user_id: String,
    /// 微信联系人没自己选过模式时用哪种：`jiajia`（加加，默认）或 `direct`（直连 Codex 会话）。
    #[serde(
        rename = "weixinConnectDefaultMode",
        default = "default_weixin_connect_mode"
    )]
    pub weixin_connect_default_mode: String,
    /// 加加的事件（等审批、出错、跑完）在没在对话时也推到微信。默认关。
    #[serde(rename = "weixinConnectPushToWeixin", default)]
    pub weixin_connect_push_to_weixin: bool,
}

impl Default for BackendSettings {
    fn default() -> Self {
        Self {
            settings_revision: String::new(),
            weixin_connect_enabled: false,
            weixin_connect_base_url: default_weixin_connect_base_url(),
            weixin_connect_token: String::new(),
            weixin_connect_account_id: String::new(),
            weixin_connect_allow_from: String::new(),
            weixin_connect_allow_outbound_attachments: false,
            weixin_connect_route_tag: String::new(),
            weixin_connect_work_dir: String::new(),
            weixin_connect_model: String::new(),
            weixin_connect_reasoning_effort: String::new(),
            weixin_connect_project_id: String::new(),
            weixin_connect_sandbox: default_weixin_connect_sandbox(),
            weixin_connect_codex_path: String::new(),
            weixin_connect_linked_user_id: String::new(),
            weixin_connect_default_mode: default_weixin_connect_mode(),
            weixin_connect_push_to_weixin: false,
        }
    }
}

fn default_weixin_connect_base_url() -> String {
    crate::connect::DEFAULT_WEIXIN_BASE_URL.to_string()
}

fn default_weixin_connect_sandbox() -> String {
    "read-only".to_string()
}

fn default_weixin_connect_mode() -> String {
    "jiajia".to_string()
}

#[derive(Debug, Clone)]
pub struct SettingsStore {
    path: PathBuf,
}

struct SettingsFileLock(File);

impl Drop for SettingsFileLock {
    fn drop(&mut self) {
        // 并发启动子进程可能继承句柄；事务结束时主动解锁，不能只等最后一个句柄关闭。
        let _ = FileExt::unlock(&self.0);
    }
}

/// 配置不应承载无界的转义膨胀或文件内容。超限时只报错，不覆盖原文件。
pub const MAX_SETTINGS_FILE_BYTES: usize = 16 * 1024 * 1024;

impl Default for SettingsStore {
    fn default() -> Self {
        Self::new(crate::host::state_dir().join("settings.json"))
    }
}

impl SettingsStore {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    pub fn weixin_outbound_policy(
        &self,
        config: &crate::connect::WeixinConnectConfig,
        stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> anyhow::Result<crate::connect::outbound::OutboundPolicy> {
        let _lock = self.write_lock()?;
        let (settings, outbound_revision) = self.load_outbound_settings()?;
        Ok(crate::connect::outbound::OutboundPolicy::bind_settings(
            self.clone(),
            config,
            &settings,
            &outbound_revision,
            stop,
        ))
    }

    pub(crate) fn try_load_committed(&self) -> anyhow::Result<Option<(BackendSettings, String)>> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(self.path.with_extension("json.lock"))?;
        match FileExt::try_lock_shared(&file) {
            Ok(()) => {
                let _lock = SettingsFileLock(file);
                self.load_outbound_settings().map(Some)
            }
            Err(error) if error.kind() == fs2::lock_contended_error().kind() => Ok(None),
            Err(error) => Err(error).context("核验微信附件权限时获取设置读锁失败"),
        }
    }

    fn load_outbound_settings(&self) -> anyhow::Result<(BackendSettings, String)> {
        let settings = self.load()?;
        let raw = self.load_raw_object()?;
        let revision = match raw.get("_weixinOutboundRevision") {
            Some(Value::String(revision)) => revision.clone(),
            None => String::new(),
            _ => anyhow::bail!("微信附件授权版本不是字符串"),
        };
        Ok((settings, revision))
    }

    fn write_lock(&self) -> anyhow::Result<SettingsFileLock> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }
        // 锁文件保持稳定，不能锁会被 atomic rename 替换的 settings inode。
        let path = self.path.with_extension("json.lock");
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(path)?;
        file.lock_exclusive().context("获取设置写锁失败")?;
        Ok(SettingsFileLock(file))
    }

    pub fn revision(&self) -> anyhow::Result<String> {
        Ok(settings_revision(
            self.read_contents()?.as_deref().map(str::as_bytes),
        ))
    }

    fn parse_contents(&self, contents: &str) -> anyhow::Result<BackendSettings> {
        serde_json::from_str(contents).with_context(|| {
            format!(
                "settings {} 解析失败，拒绝退回默认设置以免覆盖用户配置",
                self.path.display()
            )
        })
    }

    pub fn load(&self) -> anyhow::Result<BackendSettings> {
        let contents = self.read_contents()?;
        let mut settings = match &contents {
            Some(contents) => self.parse_contents(contents)?,
            None => BackendSettings::default(),
        };
        settings.settings_revision = settings_revision(contents.as_deref().map(str::as_bytes));
        Ok(settings)
    }

    pub fn save(&self, settings: &BackendSettings) -> anyhow::Result<()> {
        self.save_versioned(settings).map(|_| ())
    }

    pub fn save_versioned(&self, settings: &BackendSettings) -> anyhow::Result<String> {
        self.save_with_commit(settings, |_| Ok(()))
    }

    pub fn save_with_commit(
        &self,
        settings: &BackendSettings,
        publish: impl FnOnce(&str) -> anyhow::Result<()>,
    ) -> anyhow::Result<String> {
        self.save_with_prepared_commit(settings, |_| Ok(()), publish)
    }

    pub(crate) fn save_with_prepared_commit(
        &self,
        settings: &BackendSettings,
        prepare: impl FnOnce(&str) -> anyhow::Result<()>,
        publish: impl FnOnce(&str) -> anyhow::Result<()>,
    ) -> anyhow::Result<String> {
        let _lock = self.write_lock()?;
        let revision = self.revision()?;
        if settings.settings_revision != revision
            && !(settings.settings_revision.is_empty() && revision == "missing")
        {
            anyhow::bail!(
                "settings_revision_conflict：设置已被其他操作更新，请重载后合并；原文件未修改"
            );
        }
        let before = self.snapshot_raw_bytes()?;
        let bytes = self.prepare_save_bytes(settings)?;
        let committed = settings_revision(Some(&bytes));
        prepare(&committed)?;
        atomic_write(&self.path, &bytes)?;
        if let Err(error) = publish(&committed) {
            if self.revision()? != committed {
                anyhow::bail!("关联产物发布失败：{error}；设置已被外部修改，未覆盖新数据");
            }
            match before {
                Some(bytes) => atomic_write(&self.path, &bytes)?,
                None => {
                    fs::remove_file(&self.path)?;
                }
            }
            return Err(error).context("关联产物发布失败，设置已恢复");
        }
        Ok(committed)
    }

    fn prepare_save_bytes(&self, settings: &BackendSettings) -> anyhow::Result<Vec<u8>> {
        let previous = self.load_raw_object()?;
        let mut next = previous.clone();
        next.extend(settings_to_object(settings));
        next.remove("revision");
        update_weixin_outbound_revision(&mut next, &previous);
        serialize_settings_bounded(&Value::Object(next))
    }

    pub fn update(&self, payload: Value) -> anyhow::Result<BackendSettings> {
        let patch = payload.as_object().context("微信设置必须是对象")?;
        let _lock = self.write_lock()?;
        let previous = self.load_raw_object()?;
        let mut raw = previous.clone();
        let fields = settings_to_object(&BackendSettings::default());
        for (key, value) in patch {
            if key == "revision" {
                if value.as_str() != Some(&self.revision()?) {
                    anyhow::bail!("settings_revision_conflict：设置已更新，请重载");
                }
            } else if fields.contains_key(key) {
                raw.insert(key.clone(), value.clone());
            } else {
                anyhow::bail!("未知微信设置：{key}");
            }
        }
        let mut settings: BackendSettings = serde_json::from_value(Value::Object(raw.clone()))?;
        update_weixin_outbound_revision(&mut raw, &previous);
        let bytes = serialize_settings_bounded(&Value::Object(raw))?;
        atomic_write(&self.path, &bytes)?;
        settings.settings_revision = settings_revision(Some(&bytes));
        Ok(settings)
    }

    pub(crate) fn snapshot_raw_bytes(&self) -> anyhow::Result<Option<Vec<u8>>> {
        let Some(contents) = self.read_contents()? else {
            return Ok(None);
        };
        let bytes = contents.into_bytes();
        validate_settings_snapshot(&bytes)?;
        Ok(Some(bytes))
    }

    #[cfg(test)]
    pub(crate) fn restore_raw_snapshot(
        &self,
        snapshot: Option<&[u8]>,
        expected_revision: &str,
    ) -> anyhow::Result<()> {
        let _lock = self.write_lock()?;
        if self.revision()? != expected_revision {
            anyhow::bail!("settings_revision_conflict：回滚期间设置已有新变化，未覆盖新数据");
        }
        // 本操作写出的文件也受预算约束；超限的当前文件可能是外部新写入，不能覆盖。
        self.read_contents()?;
        match snapshot {
            Some(bytes) => {
                validate_settings_snapshot(bytes)?;
                atomic_write(&self.path, bytes)
            }
            None => match fs::remove_file(&self.path) {
                Ok(()) => Ok(()),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(error) => Err(error).context("恢复缺失 settings 文件状态失败"),
            },
        }
    }

    fn load_raw_object(&self) -> anyhow::Result<Map<String, Value>> {
        let contents = match self.read_contents()? {
            Some(contents) => contents,
            None => {
                return Ok(settings_to_object(&BackendSettings::default()));
            }
        };

        match serde_json::from_str::<Value>(&contents) {
            Ok(Value::Object(map)) => Ok(map),
            Ok(_) => Err(anyhow::anyhow!(
                "settings {} 顶层不是 JSON 对象，拒绝用默认值覆盖",
                self.path.display()
            )),
            Err(error) => Err(error).with_context(|| {
                format!(
                    "settings {} 解析失败，拒绝用默认值覆盖；请先修复该文件",
                    self.path.display()
                )
            }),
        }
    }

    fn read_contents(&self) -> anyhow::Result<Option<String>> {
        let file = match File::open(&self.path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error).context("failed to open settings"),
        };
        let reject_large_file = || {
            anyhow::anyhow!(
                "settings {} 超过 16 MiB 上限，拒绝读取或覆盖；请保留原文件并先修复",
                self.path.display()
            )
        };
        let length = file.metadata()?.len();
        if length > MAX_SETTINGS_FILE_BYTES as u64 {
            return Err(reject_large_file());
        }
        let mut bytes = Vec::with_capacity(length as usize);
        // metadata 检查后文件仍可能增长，实际读取也必须有上限。
        file.take(MAX_SETTINGS_FILE_BYTES as u64 + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() > MAX_SETTINGS_FILE_BYTES {
            return Err(reject_large_file());
        }
        Ok(Some(
            String::from_utf8(bytes).context("settings 不是有效 UTF-8，原文件未修改")?,
        ))
    }
}

fn validate_settings_snapshot(bytes: &[u8]) -> anyhow::Result<()> {
    if bytes.len() > MAX_SETTINGS_FILE_BYTES {
        anyhow::bail!("settings 快照超过 16 MiB 上限，原文件未修改");
    }
    if !serde_json::from_slice::<Value>(bytes)
        .context("settings 快照不是有效 JSON，原文件未修改")?
        .is_object()
    {
        anyhow::bail!("settings 快照顶层不是 JSON 对象，原文件未修改");
    }
    Ok(())
}

fn update_weixin_outbound_revision(next: &mut Map<String, Value>, previous: &Map<String, Value>) {
    let changed = [
        "weixinConnectEnabled",
        "weixinConnectAllowOutboundAttachments",
        "weixinConnectAllowFrom",
        "weixinConnectWorkDir",
        "weixinConnectAccountId",
        "weixinConnectToken",
        "weixinConnectBaseUrl",
        "weixinConnectRouteTag",
    ]
    .into_iter()
    .any(|key| {
        let default = match key {
            "weixinConnectEnabled" | "weixinConnectAllowOutboundAttachments" => Value::Bool(false),
            "weixinConnectBaseUrl" => {
                Value::String(crate::connect::DEFAULT_WEIXIN_BASE_URL.to_string())
            }
            _ => Value::String(String::new()),
        };
        previous.get(key).unwrap_or(&default) != next.get(key).unwrap_or(&default)
    });
    // 只记录授权变更；快速关闭再开启也不能恢复旧 permit，无关保存不影响在途附件。
    next.remove("_settingsCommitId");
    next.remove("_weixinOutboundRevision");
    if changed {
        next.insert(
            "_weixinOutboundRevision".to_string(),
            Value::String(uuid::Uuid::new_v4().to_string()),
        );
    } else if let Some(revision) = previous.get("_weixinOutboundRevision") {
        next.insert("_weixinOutboundRevision".to_string(), revision.clone());
    }
}

fn settings_revision(bytes: Option<&[u8]>) -> String {
    bytes
        .map(|bytes| format!("sha256:{:x}", Sha256::digest(bytes)))
        .unwrap_or_else(|| "missing".to_string())
}

fn settings_to_object(settings: &BackendSettings) -> Map<String, Value> {
    match serde_json::to_value(settings).unwrap_or_else(|_| Value::Object(Map::new())) {
        Value::Object(map) => map,
        _ => Map::new(),
    }
}

fn serialize_settings_bounded(value: &Value) -> anyhow::Result<Vec<u8>> {
    let bytes = serde_json::to_vec_pretty(value)?;
    validate_settings_snapshot(&bytes)?;
    Ok(bytes)
}

pub fn atomic_write(path: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    atomic_write_with(path, |file| file.write_all(bytes))
}

/// 流式原子写入：内容由 `write_contents` 直接写进临时文件，调用方不必先把
/// 完整字节拼在内存里。大文件（如历史会话的 rollout JSONL）走这条路径。
pub fn atomic_write_with(
    path: &Path,
    write_contents: impl FnOnce(&mut File) -> std::io::Result<()>,
) -> anyhow::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("failed to create directory {}", parent.display()))?;
    }

    let temp_path = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
    let write_result = (|| -> std::io::Result<()> {
        let mut temp_file = private_temp_file(&temp_path)?;
        write_contents(&mut temp_file)?;
        temp_file.flush()?;
        // rename 前必须落盘：只 flush 时内容可能还在页缓存里，断电或蓝屏后会留下
        // 已经替换成功、内容却全是 NUL 的 config.toml（#2450）。
        temp_file.sync_all()?;
        Ok(())
    })();
    if let Err(error) = write_result {
        let _ = fs::remove_file(&temp_path);
        return Err(error)
            .with_context(|| format!("failed to write temp file {}", temp_path.display()));
    }
    if let Err(error) = replace_file(&temp_path, path) {
        let _ = fs::remove_file(&temp_path);
        return Err(error).with_context(|| {
            format!(
                "failed to replace {} with {}",
                path.display(),
                temp_path.display()
            )
        });
    }
    Ok(())
}

#[cfg(not(windows))]
fn replace_file(source: &Path, target: &Path) -> anyhow::Result<()> {
    fs::rename(source, target)?;
    Ok(())
}

#[cfg(windows)]
fn replace_file(source: &Path, target: &Path) -> anyhow::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Storage::FileSystem::{
        MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
    };
    use windows::core::PCWSTR;

    let source = source
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect::<Vec<_>>();
    let target = target
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect::<Vec<_>>();
    // Codex 客户端 / 杀毒软件可能短暂持有目标文件的读句柄，MoveFileExW 会以
    // ERROR_ACCESS_DENIED / ERROR_SHARING_VIOLATION 失败。一次失败就让整次
    // 供应商切换报错对用户表现为「无法切换和保存供应商」（#2601 / #2500 /
    // #2612）。短退避重试几次，仍失败再把错误上抛。
    let mut last_error = None;
    for attempt in 0..6 {
        match unsafe {
            MoveFileExW(
                PCWSTR(source.as_ptr()),
                PCWSTR(target.as_ptr()),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        } {
            Ok(()) => return Ok(()),
            Err(error) => last_error = Some(error),
        }
        std::thread::sleep(std::time::Duration::from_millis(50 * (attempt + 1)));
    }
    Err(last_error
        .map(anyhow::Error::from)
        .unwrap_or_else(|| anyhow::anyhow!("替换文件失败")))
}

fn private_temp_file(path: &Path) -> std::io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    options.open(path)
}
