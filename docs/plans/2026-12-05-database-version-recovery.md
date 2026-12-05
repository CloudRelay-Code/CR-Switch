# CRS 数据库版本自动修复与 KR 分发 Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** 让遇到已验证 v30 格式的用户启动 CRS 后自动备份、完整保留数据并进入主界面，通过 KR 分发后续兼容规则、安装包和更新清单。

**Architecture:** Rust 启动代码在任何数据库写入前识别 SQLite 结构，普通 v29 沿用既有格式。能由内置处理逻辑完整读写的 v30 保持原版本号，首次导入使用 CRS 的独立副本。KR 发布经签名的声明性规则和安装包，客户端在本地完成所有数据库判断和操作。

**Tech Stack:** Rust、rusqlite Online Backup、Tauri 2、React/TypeScript、Vitest、cargo-nextest、Python、Minisign、Caddy。

---

## 已确认的行为

| 用户情形                                                    | 应用行为                                                                                           | 验收依据                                                                |
| ----------------------------------------------------------- | -------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------- |
| 已有或新建 v29 库                                           | 使用 v29。用户回退到支持 v29 的旧 CRS 仍能打开                                                     | 用新旧客户端各打开同一份隔离的 v29 测试库                               |
| 已有、结构已验证的 v30 库                                   | 本机先保存包含已提交 WAL 的一致性备份，随后进入主界面。首次修复和再次启动都保留 v30 和全部业务数据 | 配置、用量历史、凭据哨兵及第五条 `agy` 代理参数逐项比对，读写后再次启动 |
| 初次从 CC Switch 导入                                       | 只读打开 CC 源库。在 CRS 目录创建、校验和发布独立副本。保留源库，处理首次导入的客户端接管归属      | 首导、掉电后重试、目标已存在、源有已提交 WAL 各有用例                   |
| 历史 v30 副本含接管记录，机器上仍有 CC Switch，归属无法核实 | 保留代理记录和端口，进入主界面。用户明确启用某个客户端后，CRS 才取得该客户端的代理接管权           | 恢复、重启和退出期间，该客户端的代理配置及监听状态保持原值              |
| 未知数据库结构、无法取得一致性备份、文件占用                | 保留原库，在恢复页说明具体原因并提供适用的重试、目录、下载和联系入口                               | 核对原库及有效 WAL、半成品可见性和解除占用后的成功重试                  |
| KR 离线或暂时不可达                                         | 内置的已知 v30 可离线恢复。以后发布的格式可使用最近一次验签成功的本地规则                          | 断网启动、缓存命中、无缓存未知格式各有测试                              |
| 需要新读写逻辑的数据库                                      | KR 提供对应平台的签名 CRS 安装包。数据库始终留在用户设备上                                         | 验证更新清单、签名和匿名手动下载入口                                    |

## 开发基线与复现

基准提交为 `5178e708`。`src-tauri/src/database/mod.rs:58` 定义 v29，`src-tauri/src/lib.rs:703` 在主界面初始化前拦截未来库，`src-tauri/src/cc_profile.rs:147` 会复制含已提交 WAL 的上游数据库。旧版已有 v30 副本缺少来源记录。`src-tauri/src/mode/controller.rs:2102` 在检查共存条件前读取并清理旧接管备份，此处决定已卡住用户恢复后的客户端行为。

发行包生成的隔离样本包括 17 张表和 11 个显式索引。v29 的 `proxy_config.app_type` 允许 4 种客户端，已验证的 CC Switch 4.0.46 v30 还允许 `agy`，样本中确有第 5 条代理配置。允许读取这行数据属于兼容性要求。当前 CRS 对 Antigravity 的 `local_proxy` 能力仍按 `src-tauri/src/app_config.rs:451` 定义。

执行计划时，从本工作区根目录运行命令。`@superpowers:test-driven-development` 用于下列红绿测试，交付前用 `@superpowers:verification-before-completion` 核对实际结果。Rust 测试使用独立测试主目录。以下命令可在同一 shell 中复用。

```bash
export CC_SWITCH_TEST_HOME="$(mktemp -d)"
if test -d /tmp/cr-switch-model-parameters-target.NNTwmeQm; then
  export CARGO_TARGET_DIR=/tmp/cr-switch-model-parameters-target.NNTwmeQm
fi
pnpm install --offline --frozen-lockfile
```

`cr-switch-download.cloudrelay.cn` 和 SSH 别名 `kr` 指向 `156.9.149.102`。制定计划时，Google 与 Cloudflare 的公共 DNS 均返回该 A 记录，从本环境直连源站获得 HTTP 308，HTTPS 握手返回 `TLSV1_ALERT_INTERNAL_ERROR`。一次只读 SSH 连接在密钥交换前被远端关闭，现网的 Caddy 配置尚待部署时核实。

## 按回归用例实施

以下每一项单独执行一轮“写一个失败断言 → 验证失败 → 最小改动 → 重跑该用例”。各任务末尾的组合命令用于核对前后路径，提交前检查实际发现的测试数量。

| 任务         | 依次完成的小项                                                                                        |
| ------------ | ----------------------------------------------------------------------------------------------------- |
| 1 发行夹具   | 校验两份包摘要 → 导出 DDL → 重放并核对对象数 → 验证两种 CHECK 的插入行为                              |
| 2 本地分类   | 固定结构摘要 → 认定两种 v30 形态 → 保留 v29 迁移 → 否决未知约束 → 验证 SQL 往返 → 验证 SQLite 恢复    |
| 3 备份与首导 | 写前分类 → 构建 WAL 快照 → 校验并发布 → 绑定一次性收据 → 模拟中断和换库 → 接通首导与已有库            |
| 4 代理归属   | 构造双应用场景 → 保留外来接管行 → 阻止未认领客户端启动接管 → 验证退出和端口占用 → 单客户端显式认领    |
| 5 恢复交互   | 分类本地错误 → 显示真实路径 → 手动重新检查 → 显示一次待接管通知 → 验证语言和现有窗口行为              |
| 6 可信规则   | 验签原始字节 → 绑定用途与修订号 → 验证客户端及处理器能力 → 原子更新缓存 → 离线启动 → 测试有界在线重查 |
| 7 KR 分发    | 签署各平台安装文件 → 生成两个独立清单 → 验证临时站点 → 原子发布快照 → 配置 HTTPS → 以外部客户端验证   |
| 8 系统验收   | Windows 首导 → Windows 已有 v30 → v29 回退 → 隔离的异常/WAL/重启 → 包和规则的回退演练                 |

### Task 1: 固定 v29、v30 的发行结构夹具

改动 `src-tauri/src/database/tests.rs`，新增 `src-tauri/src/database/fixtures/cr-r1-v29.sql` 和 `src-tauri/src/database/fixtures/upstream-4.0.46-v30.sql`。基准提交为 `5178e708`。两个 SQL 文件只含建表、建索引和 `PRAGMA user_version`。数据库中的设置、凭据、供应商和历史记录均由测试自行构造。

1. 在 `database/tests.rs` 添加 `schema_reference_v29_and_v30_are_ddl_only` 和 `schema_reference_agy_check_is_a_real_format_difference`。用 `CARGO_MANIFEST_DIR/src/database/fixtures` 读取两个文件，将文件行尾规范为 LF 后在独立 `Connection::open_in_memory()?` 中 `execute_batch`。断言 `user_version` 分别为 29、30，均有 17 张业务表、11 个显式索引，逐表计数均为 0。比较 `pragma_table_xinfo('proxy_config')` 的完整返回，断言两份发行夹具列定义相同。对每个库执行 `INSERT INTO proxy_config (app_type) VALUES ('agy')`，v29 应得到 `SQLITE_CONSTRAINT_CHECK`，v30 应插入成功。再对 v30 插入 `'synthetic-unknown'`，也应得到该约束错误。
2. 运行 `cargo test --locked --manifest-path src-tauri/Cargo.toml --lib schema_reference_`。添加夹具前应因缺少指定的 SQL 文件而失败。
3. 在工作树根目录执行下面的取证命令。默认使用既有 Linux 发行验收目录。其他机器可直接使用本任务提交的 SQL。要重新取证，应先用下列 SHA-256 对应的原始 amd64 安装包，在独立 `HOME` 和 `CC_SWITCH_TEST_HOME` 创建全新 profile 并正常退出，将目录按脚本布局提供为 `CRS_FORMAT_FIXTURE_LAB`。工具拒绝活动 WAL 或 journal。用户日常 profile 不参与生成。

   ```bash
   python3 - <<'PY'
   import hashlib
   import os
   from pathlib import Path
   import sqlite3

   lab = Path(os.environ.get("CRS_FORMAT_FIXTURE_LAB", "/tmp/cr-switch-4.0.47.A3VyP3"))
   out = Path("src-tauri/src/database/fixtures")
   out.mkdir(parents=True, exist_ok=True)
   cases = [
       ("r1", "CR-Switch-v4.0.46-Linux-x86_64.deb",
        "1de93352d23675d873607efa3aaf8d65734d835994d09e39a0009e4a78d41916",
        "cr-r1-v29.sql", 29,
        "51ea101850a8b546ed225f64aae742f50b949520cf1ced624cf4f30d504296a4"),
       ("upstream-4.0.46", "CC-Switch-v4.0.46-Linux-x86_64.deb",
        "a06c056d5457327b439ca7c5d30f85e999a302d48517794f2341b36a94111fa7",
        "upstream-4.0.46-v30.sql", 30,
        "cb75780cc28c7ee205ef7cb3b1d659323756c604ffe17400669610e041b44535"),
   ]
   for case, asset, asset_hash, target, version, ddl_hash in cases:
       with (lab / "baseline-downloads" / asset).open("rb") as archive:
           digest = hashlib.sha256()
           for block in iter(lambda: archive.read(1024 * 1024), b""):
               digest.update(block)
       assert digest.hexdigest() == asset_hash, asset
       source = lab / "official-linux-profiles" / case / "profile" / ".cc-switch" / "cc-switch.db"
       assert source.is_file()
       assert all(not source.with_name(source.name + s).exists() for s in ("-wal", "-journal"))
       conn = sqlite3.connect(source.resolve().as_uri() + "?mode=ro&immutable=1", uri=True)
       assert conn.execute("PRAGMA user_version").fetchone() == (version,)
       rows = conn.execute("""
           SELECT type, sql FROM main.sqlite_schema
           WHERE sql IS NOT NULL AND name NOT GLOB 'sqlite_*'
           ORDER BY type != 'table', name COLLATE BINARY
       """).fetchall()
       assert [kind for kind, _ in rows] == ["table"] * 17 + ["index"] * 11
       payload = ("".join(sql + ";\n" for _, sql in rows)
                  + f"PRAGMA user_version={version};\n").encode("utf-8")
       conn.close()
       assert hashlib.sha256(payload).hexdigest() == ddl_hash, target
       (out / target).write_bytes(payload)
       print(target, ddl_hash)
   PY
   ```

4. 再跑 `cargo test --locked --manifest-path src-tauri/Cargo.toml --lib schema_reference_`，应有两项通过。首发 v30 比 v29 多允许的值是 Antigravity 的 `agy`。`cr-r1-v29.sql` 也与上游 4.0.45 隔离样本的 DDL 字节一致。GUI 验收可将 SQL 重放到独立测试目录里的 `cc-switch.db`，再插入合成数据。已发布夹具中的代理端口默认值为 15721，当前 CRS 的新建默认值为 15722。
5. 实施此任务时提交夹具和测试。

   ```bash
   git add src-tauri/src/database/tests.rs src-tauri/src/database/fixtures/cr-r1-v29.sql src-tauri/src/database/fixtures/upstream-4.0.46-v30.sql
   git commit -m "test(database): pin portable v29 and v30 schema fixtures"
   ```

### Task 2: 实现离线结构识别与已知 v30 的暂存库读写

新增 `src-tauri/src/database/compatibility.rs`、`src-tauri/src/database/compatibility/tests.rs`。改动 `src-tauri/src/database/mod.rs`、`src-tauri/src/database/schema.rs`、`src-tauri/src/database/backup.rs` 和 `src-tauri/src/database/backup/tests.rs`。继续使用 `SCHEMA_VERSION=29` 作为新库和历史迁移的目标。对结构已验证的 v30 保留 `user_version=30` 和 `proxy_config` 的第五行。CRS 的 Antigravity 客户端能力仍按 `AppType::Agy.spec()` 执行。

1. 用 Task 1 的夹具先写以下回归。它们的名称都应包含 `schema_compat_`，便于一次筛选。

   | 测试名                                              | 构造和断言                                                                                                                                                                                                                                                                                                               |
   | --------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
   | `schema_compat_accepts_release_and_crs_port_shapes` | 直接用发行 v30，再用其 DDL 精确替换唯一的 `listen_port INTEGER NOT NULL DEFAULT 15721` 为 15722，并在空库重建。两者命中 `AntigravityProxyV1`，15722 是已验证的合成 CRS 端口变体。写入 `agy` 的自定义端口 15888、重试次数 14、成本倍率 `'2.2'`、启用状态，以及现有 `settings` 表的测试收据，二次识别得到同一 `schemaId`。 |
   | `schema_compat_rejects_unverified_shapes`           | 对独立 v30 夹具分别构造只有 v29 白名单却标 30、变更列默认值、增加未知列、未知表、索引、同名索引更改排序或表达式、自建触发器、自建视图。逐例断言 `Unsupported`。原始 v30 改标 31 也应走未知版本。记录并比较判别前后的原始 DDL 和版本。                                                                                    |
   | `schema_compat_keeps_native_migrations_at_29`       | `create_tables_on_conn + apply_schema_migrations_on_conn` 新建得到 29。已有的 v28 ZCode 迁移仍得到 29。保持原有 `schema_migration_rejects_future_version`。另用真正的 v30 在内存运行后续初始化需要的幂等 DDL 并重复识别，命中同一白名单。                                                                                |
   | `schema_compat_roundtrips_sql_and_binary_restore`   | 使用 `TestHomeGuard` 和现有 `#[serial]` 约定。给 v30 写入四条普通代理行，以及第五行的合成配置，同时写入互相关联的 provider、endpoint、settings。SQL 导出应带实际 `PRAGMA user_version=30`。SQL 导回及 `restore_from_backup` 后分别核对行值、端口、代理选项、版本、结构 ID，校验已有文件备份。                            |
   | `schema_compat_rejects_unknown_before_staging_ddl`  | 造一个 v30 输入缺少已知索引或带不同 CHECK。分别用 SQL 和 SQLite 备份恢复，必须在暂存维护把表或索引补齐之前拒绝。比较现库原值、版本及备份清单。另保留现有触发器/视图导入拒绝测试。                                                                                                                                        |

2. 运行 `cargo test --locked --manifest-path src-tauri/Cargo.toml --lib schema_compat_`。预期分类器接口尚未定义，或现有迁移报告 v30 过新。测试中给内存库模拟真实 v29 必须跑完整迁移。仅调用 `Database::memory()` 的版本为 0。
3. 在 `database/mod.rs` 注册 `pub(crate) mod compatibility;`。下面的核心接口独立于网络、路径和用户数据。`schema_id` 对 SQLite 持久化的完整对象定义做确定性摘要，覆盖列及默认值、CHECK、外键、隐式索引、表达式索引、视图和触发器。按二进制顺序排列，字段前写入 64 位大端字节数。保留 SQL 原字节，排除精确匹配的 SQLite 自生统计表。历史库通过 ALTER 得到的列顺序、引号或附加索引可能不同。只有取得独立的 DDL 证据、重放并读写回归后才把该形态登记。本轮有两个 v30 结构 ID，首项来自发行包，第二项仅改变该表已验证的端口默认值。收据及配置保存为数据行，不参与指纹。

   ```rust
   use crate::error::AppError;
   use rusqlite::Connection;
   use sha2::{Digest, Sha256};

   use super::{Database, SCHEMA_VERSION};

   #[derive(Clone, Copy, Debug, PartialEq, Eq)]
   pub(crate) enum SchemaAdapter {
       AntigravityProxyV1,
   }

   #[derive(Clone, Copy, Debug, PartialEq, Eq)]
   pub(crate) enum SchemaDisposition {
       Native,
       Compatible(SchemaAdapter),
       Unsupported,
   }

   const V30_IDS: [&str; 2] = [
       "9d579b6a11ae8e57c887ca5e21aa93da80963ca81f5b534e5c880b9a52411f49",
       "8a6f6412317e41de0ce7c698bdf936e53b3551fa4af63419c066f1862a38a06e",
   ];

   pub(crate) fn schema_id(conn: &Connection) -> Result<String, AppError> {
       let mut digest = Sha256::new();
       digest.update(b"CRS-SQLITE-SCHEMA-1\0");
       let mut stmt = conn.prepare(
           "SELECT type, name, tbl_name, coalesce(sql,'') FROM main.sqlite_schema
            WHERE NOT (type='table' AND name=tbl_name AND (
              (name='sqlite_stat1' AND coalesce(sql,'')='CREATE TABLE sqlite_stat1(tbl,idx,stat)') OR
              (name='sqlite_stat4' AND coalesce(sql,'')='CREATE TABLE sqlite_stat4(tbl,idx,neq,nlt,ndlt,sample)')))
            ORDER BY type COLLATE BINARY, name COLLATE BINARY, tbl_name COLLATE BINARY",
       )?;
       let mut rows = stmt.query([])?;
       while let Some(row) = rows.next()? {
           for index in 0..4 {
               let value: String = row.get(index)?;
               digest.update((value.len() as u64).to_be_bytes());
               digest.update(value.as_bytes());
           }
       }
       Ok(format!("{:x}", digest.finalize()))
   }

   // 调用方提供同一个读事务、已取得的写事务或私有暂存连接。
   pub(crate) fn classify_snapshot(conn: &Connection) -> Result<SchemaDisposition, AppError> {
       let version = Database::get_user_version(conn)?;
       if (0..=SCHEMA_VERSION).contains(&version) {
           return Ok(SchemaDisposition::Native);
       }
       if version == 30 && V30_IDS.contains(&schema_id(conn)?.as_str()) {
           return Ok(SchemaDisposition::Compatible(SchemaAdapter::AntigravityProxyV1));
       }
       Ok(SchemaDisposition::Unsupported)
   }

   #[cfg(test)]
   mod tests;
   ```

   保留普通迁移循环的目标 29。`apply_schema_migrations_on_conn` 在迁移 savepoint 内处理 `version > SCHEMA_VERSION` 时，只对已识别适配器成功退出并释放 savepoint，保持版本和行原值。失败仍 rollback/release。如采用现有 `Database::in_savepoint` 包裹整个检查和循环，读版本、分类和迁移的任何错误都沿同一回滚分支退出。对 SQL 导入及 SQLite 恢复的私有暂存连接，在当前 `validate_imported_schema` 成功后先调用分类器，`Native` 走原来的建表和逐版迁移，`Compatible` 保留已验证 DDL，`Unsupported` 返回错误。两个入口分别在 `backup.rs` 的 `import_sql_string_inner_with_options` 和 `restore_from_backup_with_hook`。后者要在 vacuum 和建表前分类。继续执行各入口原有的图标校验、内置定价维护、完整性检查、备份和替换语义。`dump_sql` 已读取实际 `PRAGMA user_version`，保留这一来源。

   主库正式写入的备份、写锁和首次隔离由后续任务完成。这里只把 `classify_snapshot` 暴露给这些调用方。后续 KR 分发在离线识别器外层验证 `userVersion/schemaId/adapter/minClient`。客户端只运行已编入本机的适配器。结构摘要始终在设备内计算。

4. 运行下面的定向回归。应得到两个夹具测试通过、五个兼容测试通过，现有拒绝未来版本及恢复测试继续通过。对同一已验 v30 连续进入两次，用户代理端口、`agy` 全部选项及 `user_version` 必须一致。触发 `ANALYZE` 的标准统计表对结构 ID 无影响。未知 DDL 不发布恢复备份或更换主库。

   ```bash
   cargo test --locked --manifest-path src-tauri/Cargo.toml --lib schema_reference_
   cargo test --locked --manifest-path src-tauri/Cargo.toml --lib schema_compat_
   cargo test --locked --manifest-path src-tauri/Cargo.toml --lib schema_migration_rejects_future_version
   cargo test --locked --manifest-path src-tauri/Cargo.toml --lib restore_rejects_future_schema_before_touching_live_database
   cargo test --locked --manifest-path src-tauri/Cargo.toml --lib import_rejects_triggers_and_views
   ```

5. 实施此任务时提交分类器和暂存库集成。

   ```bash
   git add src-tauri/src/database/mod.rs src-tauri/src/database/schema.rs src-tauri/src/database/compatibility.rs src-tauri/src/database/compatibility/tests.rs src-tauri/src/database/backup.rs src-tauri/src/database/backup/tests.rs
   git commit -m "feat(database): recognize and preserve verified v30 schemas offline"
   ```

### Task 3: 两个启动入口共用写前检查，首次接纳 v30 时保存完整快照

**文件**　新增 `src-tauri/src/database/admission.rs`。修改 `database/mod.rs` 的 `Database::init`、`database/backup.rs` 的 SQLite 快照和导出入口、`cc_profile.rs` 的 `prepare/import_profile`、`lib.rs` 的 setup。Rust 路径均从 `src-tauri/src/` 起算。测试放在 `database/backup/tests.rs` 和 `cc_profile.rs`。

- [ ] **1. 写失败测试。** 在 `database/backup/tests.rs` 复用 `TestHomeGuard`。载入 Task 1 的 `include_str!("../fixtures/upstream-4.0.46-v30.sql")`，写入合成设置和接管备份，保持一个打开的 WAL 连接并关闭自动 checkpoint。现有库测试直接调用 `Database::init()`。首导测试在 CC 源额外保持一笔未提交事务，通过 `import_profile` 检查备份含已提交行及全部原始对象，并逐表核对主库的业务数据。测试名使用 `schema_admission_` 前缀。

  ```rust
  #[test]
  #[serial]
  fn schema_admission_backs_up_existing_v30_once() -> anyhow::Result<()> {
      let home = TestHomeGuard::new();
      let path = crate::config::get_app_config_dir().join("cc-switch.db");
      let writer = Connection::open(path)?;
      writer.execute_batch(include_str!("../fixtures/upstream-4.0.46-v30.sql"))?;
      writer.execute_batch("PRAGMA user_version=30; PRAGMA journal_mode=WAL;
          PRAGMA wal_autocheckpoint=0;
          INSERT INTO settings(key,value) VALUES('fixture_theme','before');")?;
      drop(Database::init()?);
      drop(Database::init()?);
      let dir = home.path().join(".cr-switch/schema-compat/snapshots");
      let backups = std::fs::read_dir(&dir)?.collect::<Result<Vec<_>, _>>()?;
      assert_eq!(backups.len(), 1);
      let saved = Connection::open_with_flags(backups[0].path(), rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
      assert_eq!(Database::get_user_version(&saved)?, 30);
      assert_eq!(saved.query_row("SELECT value FROM settings WHERE key='fixture_theme'", [],
                                 |row| row.get::<_, String>(0))?, "before");
      Ok(())
  }
  ```

- [ ] **2. 运行红灯。** `cargo test --locked --offline --manifest-path src-tauri/Cargo.toml --lib schema_admission_`。第一例 `schema_admission_backs_up_existing_v30_once` 应因现有初始化拒绝 v30 或缺少写前备份失败。首导的 `schema_admission_import_keeps_committed_wal_and_original_proxy_rows` 应因缺少完整原始备份或错误发布失败。

- [ ] **3. 实现。** 已存在的文件用 `READ_ONLY` 作早期探测。`Database::init` 对实际打开的文件使用不带 `CREATE` 的连接，在第一次写入、切 WAL、`create_tables` 和迁移前重新分类。只有路径解析明确返回 `NotFound` 才允许独占新建空文件，`AlreadyExists` 时改为打开并检查实际胜出的文件。健康 v29 保留现有版本，未知形状以 `StartupDbIssue` 结束。删掉 `lib.rs` 预检出错仍继续可写初始化的分支。下例是兼容 v30 的事务顺序，函数名沿用 Task 2。

  ```rust
  let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Deferred)?;
  let disposition = classify_snapshot(&tx)?; // 第一次读固定 SQLite 快照
  let SchemaDisposition::Compatible(adapter) = disposition else {
      return finish_native_or_block(tx, disposition);
  };
  let source_schema = schema_id(&tx)?;
  if let Some(receipt) = prepare_first_acceptance(&tx, &target, &source_schema, adapter)? {
      receipt.bind_to_database(&tx)?; // 已核实的两种 v30 DDL 均齐全，无需补建
  }
  tx.commit()?;
  ```

  - 真正以可写模式打开现有文件时，在读快照前设置 `conn.set_db_config(rusqlite::config::DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)?`，防止预检与打开间文件被替换后，拒绝并关闭连接时触发 SQLite 的最后连接 checkpoint。仅在本次重新分类、备份和事务提交成功且即将进入正常运行时恢复原有连接配置。加入“早期探测后换成未来格式且有已提交 WAL”的回归，对拒绝路径核对数据库和 WAL 内容。只读快照操作全程保留 WAL 可见性。`immutable=1` 只用于已经正常退出、已确认没有 WAL 的测试样本。
  - `prepare_first_acceptance` 在源事务仍只有读操作时调用 SQLite Backup API。每次 `step` 推进一批页，遇 `More` 继续，`Busy/Locked` 在统一截止时间内等待重试。目标是设备目录 `schema-compat/snapshots/` 下私有临时文件。转为单文件 `journal_mode=DELETE`，运行 `quick_check`、核对源 `user_version` 和结构，关闭 SQLite 句柄，流式算 SHA-256，`sync_all` 并以 `<sha256>.db` 无覆盖发布，保证目录项持久化后再提交主库事务。Unix 同目录发布后同步目录，Windows 使用支持写穿透的同卷无覆盖移动，共享锁释放后有界重试。复用 `backup.rs` 现有的暂存和完整性检查，独立目录避开日常备份的数量/容量清理。磁盘满、校验失败或超时返回分类错误。
  - 区分结构 ID 和此次原始备份文件的 SHA-256。设备本地收据记录规则/adapter、原始快照 SHA-256、数据库的随机实例 nonce、目标文件身份（Unix `dev+ino`，Windows 卷序列号和文件 ID）及已确认的来源。把随机 nonce 插入现有 `settings` 的 CRS 专用元数据行，如 `cr_switch/schema_admission/v1/<nonce>`，保留全部原有业务键。先持久化以 nonce 命名的本地收据，再提交实例绑定。重复启动只有实际文件身份、库内 nonce、本机收据和已发布快照对应时才复用，仍逐次验证结构。本机收据不含密钥或业务行。SQL/云导出排除 CRS 自建的收据元数据。SQL/云/二进制恢复入口对传入镜像按新来源重新接纳，远端或外来 nonce 单独不能跳过备份或授予客户端接管权。
  - 两个进程看见同一代时，临时名独立，同一快照最终名只允许一方发布。遇 `AlreadyExists` 须核验现有文件哈希及完整性。源事务晋升写者时若报 `SQLITE_BUSY_SNAPSHOT` 或锁冲突，回滚、重开事务、重读版本/结构/收据。在短截止时间内重试。变成未知结构立即停。临时文件或已准备但未绑定的收据不生效，快照已发布而收据未提交时，下次可验证并复用同内容快照。重试不得在已有写事务上从同一连接执行 `sqlite3_backup`。
  - 首导由 `cc_profile::prepare` 明确返回可启动或待处理结果。只读打开 CC 源，固定读快照并在线复制到 CRS 目标同目录的私有暂存库。对这份原始镜像运行上述完整备份与同一接纳函数，校验完成后再发布技能等既有配套文件，主库最后 `persist_noclobber`，同卷发布保留文件身份。目标已被另一实例占用时重新检查胜出的数据库。已有目标与 CC 源的文件身份相同（如硬链接）时保持只读并报告目录冲突。未知首导将源路径及原因交给恢复页，目标保持未发布，下次启动重新探测。已有未知副本留在原位。整个过程不对 CC 源修改 journal 模式、checkpoint 或执行 SQL 写入。源 WAL 无法按只读方式打开时走可重试错误，保留已提交的 WAL 状态。

- [ ] **4. 运行绿灯。** 运行步骤 2 的命令，再运行 `cargo test --locked --offline --manifest-path src-tauri/Cargo.toml --lib cc_profile::tests`。新增断言覆盖 v29 无兼容备份、v30 主库与备份原版本均为 30、同一实例新增用户数据后重启复用既有收据、同名换文件或外来 nonce 后重新备份、同一代并发只发布一份、备份后写者改变数据时采用重判过的新快照、发布前/绑定前中断可重入、损坏/未知/备份失败后源数据与目标文件状态正确。预期全部通过。占用测试用隔离数据库及文件锁，并在 Windows 验证锁释放后重试成功。

- [ ] **5. 小提交。** `git add src-tauri/src/database/admission.rs src-tauri/src/database/mod.rs src-tauri/src/database/backup.rs src-tauri/src/database/backup/tests.rs src-tauri/src/cc_profile.rs src-tauri/src/lib.rs`，然后 `git commit -m "feat(database): snapshot verified schemas before first admission"`。

### Task 4: 首导和归属不明的旧副本按客户端启用代理

**文件**　修改 `src-tauri/src/cc_profile.rs`、`database/admission.rs`、`live/engine.rs`、`mode/state.rs`、`mode/operation.rs`、`mode/controller.rs`、`services/proxy.rs`、`commands/proxy.rs`、`lib.rs`。主界面涉及 `src/types/proxy.ts`、`src/components/providers/mode/SwitchModePanel.tsx` 及 `src/i18n/locales/{de,en,ja,ko,ru,tr,zh,zh-TW}.json`。测试放进 `src-tauri/src/mode/controller/mode_tests.rs` 和 `tests/components/SwitchModePanel.test.tsx`。

- [ ] **1. 写失败测试。** 组合现有 `startup_leaves_the_parallel_cc_switch_proxy_in_place` 的双应用 fixture 和 `startup_moves_legacy_takeover_state_over_to_the_modes` 的旧备份，覆盖 `enabled=true/false`。在隔离目录准备 v30、副本所属未核实、CC 代理正在监听，CRS 设备目录还留有另一份数据库的旧 pending。主界面可打开，重复启动、后台重写、退出后共享客户端的路由字段/原生合成文件、接管备份及原始端口一致，CRS 没有监听。再通过现有命令只启用 Claude，断言 Codex 仍待用户选择。

  ```rust
  let before = settings();
  let old_port = state.db.get_listen_config().await?.listen_port;
  startup(&state).await;
  startup(&state).await;
  detach_all(&state).await;
  assert_eq!(settings(), before);
  assert!(state.db.get_live_backup(&AppType::Claude).await?.is_some());
  assert_eq!(state.db.get_listen_config().await?.listen_port, old_port);
  assert!(!state.proxy_service.is_running().await);
  ```

- [ ] **2. 运行红灯。** `cargo test --locked --offline --manifest-path src-tauri/Cargo.toml --lib schema_ownership_`。首例 `schema_ownership_preserves_parallel_proxy_through_restart_and_exit` 应因现有 `startup_app` 在判断共存前就归档删除旧备份行、尝试接管或写回直连而失败。

- [ ] **3. 实现。** 仅在已核实 v30 中处理以下运行条件。新首导的本地收据明确记录 CC 来源。历史库有 CC 共存且当前数据库代没有可核实的本机接管授权时，持久记录该代待认领。CC 之后关闭或移动不会让下一次启动突然接管。数据库路径、时间、`PROXY_MANAGED`、端口及旧 `live-state.json` 单独均无法证明归属。已有合法本机记录继续生效，v29 走现有逻辑。
  - 在 `lib.rs` 建立 `AppState`、调用 `recover_on_startup` 前，为待认领的实例选择 `device_dir()/schema-compat/<nonce>/live-state.json`。`DeviceStore::for_device()` 只切换 `state_path`，其余设备资源沿用各自位置。保留历史未绑定的状态和 pending 文件。新代中按客户端保存认领，旧意图不会被 `lock_settled` 或退出补写。后台自动路由重写、启动、`detach_all` 在进入 `lock_settled` 和 `drain_legacy_backup` 前判断此客户端是否允许自动操作。待认领时保留原始数据库开关、路由和备份行，保持客户端当前连接，正常打开其他数据。候选 v30 不运行旧首导的全表 `UPDATE proxy_config` 或 `DELETE FROM proxy_live_backup`。

  ```rust
  // 由 startup 原有逐客户端循环调用，单个客户端的错误沿用原有日志和继续策略。
  async fn restore_app_at_startup(state: &AppState, app: &AppType) -> Result<(), String> {
      if !state.db.allows_automatic_route_writes(app).map_err(err)? {
          return Ok(()); // 位于 lock_settled、drain、attach 和失败回退之前
      }
      let _guard = lock_settled(state, app).await.map_err(err)?;
      if state.db.has_scoped_route_ownership() {
          return reattach_device_mode(state, app).await; // 只读该代已认领的本机模式
      }
      startup_app(state, app).await
  }
  ```

  - `get_app_mode` / `AppModeView` 增加 `takeoverDeferred`。所有未授权客户端都跳过自动接管。只向确有保存的代理开关、旧接管备份、待接管记录或代理地址的客户端展示“设置已保留，启用本地路由后由 CR-Switch 接管”。继续用 `set_proxy_takeover_for_app(enabled=true, stack, route)` 和 `enter_with_route`。把本次认领加入现有 `PendingTarget`，与成功发布的代理契约在同一次 `commit_target` 设备状态更新内落定。绑定失败、凭据无效或用户取消都保留待认领，处理失败时不写回直连。崩溃后只恢复本机同一代已明确发起的 pending。再次启动已认领应用使用本机模式，跳过该代遗留的外来接管备份行。每个应用独立。
  - 新首导把原有隔离端口选择 `15722/15723` 保存为本机有效端口。`ProxyService` 启动监听、构造客户端 URL 和检查监听状态读同一有效值。显式改端口后使用用户设置。历史旧副本沿用原端口，如果显式接管时端口仍被 CC 占用，返回已有端口设置入口再重试。让服务 bind 成功后再保存相关运行开关，保留绑定失败前的路由和客户端文件。

- [ ] **4. 运行绿灯。** 运行步骤 2 的命令，再运行 `cargo test --locked --offline --manifest-path src-tauri/Cargo.toml --lib mode::controller::mode_tests::startup_`、`cargo test --locked --offline --manifest-path src-tauri/Cargo.toml --lib services::proxy::` 和 `pnpm exec vitest run tests/components/SwitchModePanel.test.tsx`。新增 `schema_ownership_claims_only_selected_app`、`schema_ownership_resumes_only_bound_pending`、`schema_ownership_port_collision_keeps_client_untouched` 检查主动启用、跨代 pending、中断重启和有监听器的冲突。组件测试确认首次渲染不接管，点击后只发送所选客户端。预期新旧测试均通过。

- [ ] **5. 小提交。** 只暂存本任务“文件”列出的实际改动及测试，执行 `git commit -m "fix(proxy): require a local claim for ambiguous imported routes"`。

### Task 5: 把数据库恢复原因和下一步带到真实启动窗口

**改动文件**

- 在 `src-tauri/src/init_status.rs`、`src-tauri/src/lib.rs`、`src-tauri/src/commands/{config,misc}.rs` 接入 Task 3、4 的启动结果。入口依次为首次导入 `cc_profile::prepare`、已有库预检与 `Database::init`。已有 JSON 配置加载提示、普通重启和托盘逻辑有独立调用方。
- 修改 `src/main.tsx`、`src/components/DatabaseUpgrade.tsx`、`src/App.tsx`、`src/types/proxy.ts`、`src/components/providers/mode/SwitchModePanel.tsx`、`src/lib/crSwitch.ts` 和 `src/i18n/locales/{de,en,ja,ko,ru,tr,zh-TW,zh}.json`。保留现有 `AuthorContact` 的微信复制动作。下载站首页为 `https://cr-switch-download.cloudrelay.cn/`，仓库地址仍供有权限的维护者使用。安装程序更新清单 `/latest.json` 和数据库规则信封 `/database/compatibility-v1.json` 分别由各自后端处理。
- 扩充 `tests/components/DatabaseUpgrade.manualRelease.test.tsx`、`tests/components/SwitchModePanel.test.tsx` 和 `tests/integration/App.test.tsx`。在 `tests/msw/handlers.ts` 增加成功通知的默认空响应。新增启动分派测试 `tests/integration/databaseRecoveryStartup.test.tsx`，沿用 `tests/integration/appUpdateStartup.test.tsx` 的 Tauri mock。

**第 1 步　先写失败用例。** 保留旧 payload 和 JSON 错误的路由用例。未知结构、占用、备份失败、权限/空间和损坏各有独立预期。测试同时覆盖触发错误的文件、源与目标目录不同、已有库只有目标目录、目录已不可用、双击重试、IPC 失败后可再点、关闭恢复窗直接退出。渲染期间不应查询设置、启动代理、检查安装包更新或发 HTTP。更新现有组件测试的翻译 mock，让它根据真实英文语言包解析完整 key 并插值，避免现有只解析第二段的 mock 遮盖分类文案。下面是同文件内的两个关键用例，复用其 `render`、`userEvent`、`invoke` 和 `DatabaseUpgrade` 导入。

```tsx
it("opens the source or destination selected in the recovery window", async () => {
  const user = userEvent.setup();
  vi.mocked(invoke).mockClear();
  render(
    <DatabaseUpgrade
      payload={{
        kind: "database_recovery",
        reason: "unsupported_schema",
        path: "/old/cc-switch.db",
        error: "Unrecognized proxy_config definition",
        source_path: "/old/cc-switch.db",
        target_path: "/new/cc-switch.db",
        db_version: 30,
        supported_version: 29,
      }}
    />,
  );
  expect(screen.getByText(/new databases use v29/i)).toBeVisible();
  expect(screen.getByText(/verified.*v30/i)).toBeVisible();
  expect(invoke).not.toHaveBeenCalled();
  await user.click(screen.getByRole("button", { name: /open source folder/i }));
  await user.click(
    screen.getByRole("button", { name: /open destination folder/i }),
  );
  expect(vi.mocked(invoke).mock.calls).toEqual([
    ["open_startup_database_folder", { side: "source" }],
    ["open_startup_database_folder", { side: "target" }],
  ]);
});

it("requests one restart when the user double-clicks recheck", async () => {
  const user = userEvent.setup();
  vi.mocked(invoke).mockClear();
  vi.mocked(invoke).mockResolvedValueOnce(true);
  render(
    <DatabaseUpgrade
      payload={{
        kind: "database_recovery",
        reason: "database_busy",
        path: "/profile/cc-switch.db",
        error: "SQLITE_BUSY",
        target_path: "/profile/cc-switch.db",
      }}
    />,
  );
  expect(screen.getByText(/close the application.*database/i)).toBeVisible();
  await user.dblClick(
    screen.getByRole("button", { name: /recheck and restart/i }),
  );
  expect(vi.mocked(invoke).mock.calls).toEqual([["restart_app"]]);
});
```

启动分派用 `get_init_error` mock 新载荷，断言渲染恢复页且没有 `get_settings`。随后用 `kind: null` 的 JSON 载荷断言原有配置对话框。正常成功用例 mock 一次 `get_db_recovery_notice` 返回 `["claude", "codex"]`，验证两名客户端出现在通知中。切换应用应等待 `useAppMode` 返回当前应用真实数据。只在 `takeoverDeferred` 为真的客户端显示说明。测试实际操作路由/聚合确认框，用户确认前 `set_proxy_takeover_for_app` 调用数为零，确认一次仅处理当前 `appType`。覆盖确认出错仍显示提示、成功刷新后消失、另一个客户端仍待处理。

**第 2 步　确认基准会失败。**

```bash
pnpm test:unit --project=jsdom tests/components/DatabaseUpgrade.manualRelease.test.tsx tests/components/SwitchModePanel.test.tsx tests/integration/databaseRecoveryStartup.test.tsx tests/integration/App.test.tsx
```

当前 `src/main.tsx:108` 仅将 `db_version_too_new` 送入恢复页，其他启动错误从 `:122` 进入 JSON 对话框。`src-tauri/src/lib.rs:598` 的首次导入错误直接退出 setup，`:729` 的预检错误继续执行建库。新用例应在这些行为上失败。

**第 3 步　接入分类、重试和接管提示。**

1. `StartupDbIssue` 在发生处保留 SQLite 或 I/O 原因和阶段，再构造 `InitErrorPayload`。沿用 `path` 表示此次操作出错的文件，另附 `source_path: Option<String>`、`target_path: Option<String>`（实际数据库全路径）、`reason`。新数据库恢复载荷使用 `kind = "database_recovery"`。普通 JSON 错误继续使用原字段。序列化字段用既有 snake_case，缺少的版本或源路径不显示。可记录构建的安装版本和所用规则版本，详情仅含操作、对象名、系统或 SQLite 错误码，不带用户行、密钥或签名材料。每份足以阻断启动的数据库错误先保存 payload，随后让主窗口可见并返回 `Ok(())`，不初始化 `AppState`。正常运行中的其他数据库操作保持自己的错误通路。

   ```rust
   impl InitErrorPayload {
       pub(crate) fn is_database_recovery(&self) -> bool {
           matches!(self.kind.as_deref(),
               Some("database_recovery") | Some("db_version_too_new"))
       }
   }

   fn show_startup_database_recovery(
       handle: &tauri::AppHandle,
       payload: crate::init_status::InitErrorPayload,
   ) {
       use tauri::Manager;
       crate::init_status::set_init_error(payload);
       if let Some(window) = handle.get_webview_window("main") {
           #[cfg(target_os = "windows")]
           let _ = window.set_skip_taskbar(false);
           crate::window_fit::fit_to_work_area(&window);
           let _ = window.show();
           let _ = window.set_focus();
       }
   }
   ```

   首导 `Blocked(issue)`、已有库读预检及进入写初始化前的错误都调用此函数。`src-tauri/src/lib.rs:556` 关闭恢复窗也用 `is_database_recovery()`。在 `src/main.tsx` 的 `bootstrap` 用同一组 kind 优先路由，复用已存在的 ThemeProvider、错误边界和 Toaster。任一数据库恢复状态均先于正常 App 的副作用。保留兼容旧的 `db_version_too_new` 载荷。

2. 新增 `open_startup_database_folder`，注册在 `lib.rs` 现有 `open_app_config_folder` 旁。旧命令在 `commands/config.rs:244` 总是打开 CRS 配置目录，路径缺失时还会新建。首导用户需要能实际定位 CC 源目录。此新命令只接受源/目标，目录由保存的启动错误确定。目标尚未生成时显示目标路径并在操作返回错误时给出提示。源、目标相同只呈现一个目标动作。核心函数如下。

   ```rust
   #[derive(serde::Deserialize)]
   #[serde(rename_all = "lowercase")]
   pub enum RecoveryFolder { Source, Target }

   fn recovery_directory(
       issue: &crate::init_status::InitErrorPayload,
       side: RecoveryFolder,
   ) -> Result<std::path::PathBuf, String> {
       use std::path::Path;
       if !issue.is_database_recovery() {
           return Err("No database recovery is active".into());
       }
       let file = match side {
           RecoveryFolder::Source => issue.source_path.as_deref(),
           RecoveryFolder::Target => issue.target_path.as_deref().or_else(|| {
               (issue.kind.as_deref() == Some("db_version_too_new")).then_some(issue.path.as_str())
           }),
       }.ok_or_else(|| "No directory recorded for this operation".to_owned())?;
       let directory = Path::new(file).parent()
           .filter(|p| p.is_absolute() && p.is_dir())
           .ok_or_else(|| "The recorded database directory is unavailable".to_owned())?;
       Ok(directory.to_path_buf())
   }

   #[tauri::command]
   pub async fn open_startup_database_folder(
       handle: tauri::AppHandle,
       side: RecoveryFolder,
   ) -> Result<(), String> {
       let issue = crate::init_status::get_init_error()
           .ok_or_else(|| "No database recovery is active".to_owned())?;
       crate::host_open::open_path(&handle, &recovery_directory(&issue, side)?)
   }
   ```

3. 页面依据 `reason` 给出动作。`unsupported_schema` 显示“此数据库使用 v30。CR-Switch 新建数据库使用 v29，并兼容经验证的上游 v30 结构。本次结构未匹配当前可用规则。请保留配置目录，重新检查或下载兼容版本。”其中 v30 来自 `db_version`，已有兼容说明中的 v30 来自随构建核验的规则能力。未来 v31 应显示 v31。加入本地规则状态，如离线或规则签名验证失败，明确“未取得可验证的新规则，已保留原文件”。`database_busy` 提示退出占用程序后重新检查。`backup_failed` 显示备份路径和失败原因。空间不足提示释放对应卷空间，权限不足提示检查来源的读权限及 CRS 目标的写权限。`open_failed` 报实际路径与权限原因，`damaged_database` 提示完整性检查失败并保留文件和既有备份。保留作者联系方式、退出，下载按钮使用 `open_external` 打开 CRS 下载站首页。前端服务器或规则请求失败时保持恢复页可操作。

   “重新检查并重启”只触发一次 `restart_app`。其 `commands/settings.rs:334` 不要求 `AppState`，退出清理及 checkpoint 使用 `try_state`。Rust setup 成功读取数据库后先试内置和已验签缓存。结构仍未匹配时，释放数据库句柄，再对固定 KR 信封最多做一次有超时的 GET，随后重新打开文件并复核实际结构。仍未匹配就留在恢复窗。占用、权限、损坏和备份错误按本地原因处理。现有可识别 v30 离线直接进正常 App。React 挂载、StrictMode 重挂载、计时器和通知点击都不触发规则下载或应用安装。下面的处理函数放进组件并绑定到原按钮布局，IPC 报错恢复按钮且呈现本地化 `actionError`。返回成功后继续锁住按钮直至原进程退出。

   ```tsx
   const restartRequested = useRef(false);
   const [restarting, setRestarting] = useState(false);
   const [actionError, setActionError] = useState<string | null>(null);

   async function recheck() {
     if (restartRequested.current) return;
     restartRequested.current = true;
     setRestarting(true);
     setActionError(null);
     try {
       if (!(await invoke<boolean>("restart_app"))) {
         throw new Error(t("dbUpgrade.restartFailed"));
       }
     } catch {
       restartRequested.current = false;
       setRestarting(false);
       setActionError(t("dbUpgrade.restartFailed"));
     }
   }

   async function openRecoveryFolder(side: "source" | "target") {
     setActionError(null);
     try {
       await invoke("open_startup_database_folder", { side });
     } catch {
       setActionError(t("dbUpgrade.folderUnavailable"));
     }
   }
   ```

4. 成功但接管归属待确认时进入正常主界面。仅在 Task 4 的本地恢复/认领状态成功落盘且本次首次产生待确认客户端时，发布一次 `Vec<String>` 通知。用 `init_status.rs` 现有 `take_skills_migration_result` 的模式，新增 `get_db_recovery_notice`，独立于原先返回 bool 的 `get_migration_result`。正常 App 启动效仿 `src/App.tsx:907` 的迁移通知，使用应用现有显示名，带稳定 toast ID。服务端一次消费可避免 StrictMode 重复通知。通知示例“数据已恢复。Claude、Codex 的接管归属尚未确认。如需接管，请在对应客户端的供应商页面启用路由或聚合模式。”使用当前应用实际支持的模式。切换客户端后，通过已有 `useAppMode(app)` 实时读取 `takeoverDeferred`，与 `isPlaceholderData` 一起判断，避免把上个客户端的提示带过来。显示在 `src/components/providers/mode/SwitchModePanel.tsx:615` 的模式控制附近。保留原确认窗口及 `useModeActions.enter` → `set_proxy_takeover_for_app` → 刷新 `["providers", app]` 的路径。确认失败仍为待确认，成功后只认领当前客户端。

   ```rust
   static DB_RECOVERY_NOTICE: std::sync::OnceLock<std::sync::Mutex<Option<Vec<String>>>> =
       std::sync::OnceLock::new();

   pub(crate) fn record_db_recovery_notice(mut apps: Vec<String>) {
       apps.sort();
       apps.dedup();
       if apps.is_empty() { return; }
       let cell = DB_RECOVERY_NOTICE.get_or_init(Default::default);
       if let Ok(mut notice) = cell.lock() { *notice = Some(apps); }
   }

   #[tauri::command]
   pub fn get_db_recovery_notice() -> Option<Vec<String>> {
       DB_RECOVERY_NOTICE.get()?.lock().ok()?.take()
   }
   ```

   通知存放于 `init_status.rs` 或由 `commands/misc.rs` 薄包装导出，按实际模块在 `tauri::generate_handler!` 注册。保留原 v29 JSON 迁移通知。原生技术原因保留在本机。按钮文案、缺失目录和重启失败反馈均来自八份现有语言资源。

**第 4 步　跑回归。** 重跑第 2 步，加 `pnpm typecheck` 与 `pnpm test:unit tests/lib/registeredCommands.test.ts tests/components/AboutSection.update.test.tsx tests/integration/appUpdateStartup.test.tsx`。用 Rust 单测确认 `recovery_directory` 只打开已存在且记录的目录、配置错误不接受该命令、两种数据库恢复载荷均能正确退出。可用 `cargo nextest run --locked --offline --manifest-path src-tauri/Cargo.toml --lib -E 'test(init_status::tests::) | test(recovery_directory)'`。分别验证未知数据库重新检查一次、离线已验证 v30 零规则请求、手动下载只打开下载站、取消接管保持设置与客户端文件原样。

**第 5 步　提交已验收的恢复交互。** 检查 `git diff --check`，仅暂存本任务修改的启动、恢复、模式展示、测试和语言文件，提交 `feat(database): guide recovery and explicit client takeover`。

### Task 6: KR 兼容规则验签、离线缓存与有界重试

**文件**

- 新建 `src-tauri/src/database/compat_catalog.rs` 和 `src-tauri/tests/fixtures/schema_catalog/`。在 `src-tauri/src/database/mod.rs` 注册模块，连接 Task 2 的结构分类及 Task 5 的恢复入口。
- 修改 `src-tauri/Cargo.toml`、`src-tauri/Cargo.lock`。显式依赖已在锁文件中的 `minisign-verify` 0.2.5 和 `semver` 1.x，沿用 `base64`、`serde`、`reqwest`、`sha2`。公钥来自编译时纳入的 `src-tauri/tauri.conf.json`。
- 新建 `scripts/packages/schema_catalog.py` 与 `scripts/packages/test_schema_catalog.py`。签署端复用 `scripts/packages/release.py:140`。存储公开规则的受控源文件为 `deploy/cr-switch-download/catalog.json`。

1. 写红测 `signed_catalog_accepts_matching_adapter_offline`、`catalog_rejects_invalid_signature_and_revision_reuse`、`catalog_refresh_keeps_last_good_after_tls_or_size_error`。用测试密钥签三个合成目录，覆盖修订号递增、同号不同内容、低版本回放。篡改 JSON、用别的公钥、伪造签名、传入未知处理器及高于当前客户端的 `minClient`。注入测试 HTTP 端点，记录请求只有一个固定路径，不带本地数据库参数。测试私钥只在临时目录生成，夹具只收录公开字节、公钥和签名。
2. 运行 `cargo nextest run --locked --manifest-path src-tauri/Cargo.toml --profile ci --lib -E 'test(signed_catalog_) | test(catalog_rejects_invalid_) | test(catalog_refresh_keeps_)'` 和 `python3 -B -m unittest discover -s scripts/packages -p 'test_schema_catalog.py'`。红测必须已被发现，失败点是验签、缓存或规则解析尚未实现。
3. 约定单一匿名 `GET /database/compatibility-v1.json`。信封内 `payload` 是原始 JSON 字节的 Base64，`signature` 是 Tauri 签名文件内容（Base64 编码的 Minisign 文本）。签名覆盖用途、格式版本、单调递增的修订号和每一条规则。每条规则只含 `userVersion`、`schemaId`、`adapter`、`minClient`。`schemaId` 指 Task 2 生成的结构指纹，`minClient` 来自实际承载处理器的发行版本。尚未签发的构建用内置规则。规则发布流水线在临时库验证处理器的读写往返后才签名，新字段需要对应的已编译处理器才能开放写入。

   `src-tauri/src/database/compat_catalog.rs` 的验签入口如下。仓库已有的 Tauri 包签名支持预哈希 Minisign，测试签名的算法标识为 `ED`。

```rust
use base64::{engine::general_purpose::STANDARD, Engine as _};
use minisign_verify::{PublicKey, Signature};
use semver::Version;
use serde::Deserialize;
use std::collections::BTreeSet;

const CATALOG_URL: &str =
    "https://cr-switch-download.cloudrelay.cn/database/compatibility-v1.json";
const MAX_ENVELOPE_BYTES: usize = 256 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    payload: String,
    signature: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Rule {
    user_version: i32,
    schema_id: String,
    adapter: String,
    min_client: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Catalog {
    domain: String,
    format: u32,
    revision: u64,
    rules: Vec<Rule>,
}

fn verify_envelope(bytes: &[u8], public_key_b64: &str) -> Result<(Catalog, Vec<u8>), String> {
    if bytes.len() > MAX_ENVELOPE_BYTES {
        return Err("catalog exceeds size limit".into());
    }
    let envelope: Envelope = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let decode = |s: &str| STANDARD.decode(s.trim()).map_err(|e| e.to_string());
    let key_bytes = decode(public_key_b64)?;
    let key_text = std::str::from_utf8(&key_bytes).map_err(|e| e.to_string())?;
    let key = PublicKey::decode(key_text).map_err(|e| e.to_string())?;
    let sig_bytes = decode(&envelope.signature)?;
    let sig_text = std::str::from_utf8(&sig_bytes).map_err(|e| e.to_string())?;
    let signature = Signature::decode(sig_text).map_err(|e| e.to_string())?;
    let payload = decode(&envelope.payload)?;
    key.verify(&payload, &signature, false).map_err(|e| e.to_string())?;
    let catalog: Catalog = serde_json::from_slice(&payload).map_err(|e| e.to_string())?;
    if catalog.domain != "cr-switch.database-compatibility" || catalog.format != 1
        || catalog.revision == 0 {
        return Err("unsupported catalog".into());
    }
    let mut seen = BTreeSet::new();
    for rule in &catalog.rules {
        let lower_hex = rule.schema_id.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c));
        if rule.user_version <= 29 || rule.schema_id.len() != 64 || !lower_hex
            || rule.adapter.is_empty() || Version::parse(&rule.min_client).is_err()
            || !seen.insert((rule.user_version, rule.schema_id.as_str())) {
            return Err("invalid compatibility rule".into());
        }
    }
    Ok((catalog, payload))
}
```

`SchemaAdapter::AntigravityProxyV1` 使用内置的布局和读写约束。客户端根据实际结构指纹和版本选择匹配规则，再校验 `minClient` 及编译到该安装包的处理器。规则中出现未知处理器时，该条只能提示升级。所有数据操作都由 Rust 处理器完成，JSON 解析使用字段白名单。

集成时把 Task 2 的纯内置入口扩展为 `classify_snapshot_with_rules(conn, &rules, &client_version)`。启动、首导、SQL 导入和 SQLite 备份恢复都传入同一次操作固定的规则视图。Task 2 的无参规则包装函数用于 v29 和内置夹具测试。在 v30 以上只有匹配签名规则、安装版本和内置处理器三项均满足，才开启兼容写入。首版处理器的实际写入边界按下表编码并测试。

| 输入条件                                                                               | 处理器判定                                                                                                                                                                                                   |
| -------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| 完整结构指纹与已内置的 v30 模板相同，版本号不同                                        | KR 规则需单独批准这个版本和指纹，原标号保留                                                                                                                                                                  |
| 具有已签发的完整指纹，差异仅为普通查询索引                                             | 表、约束、外键、隐式和显式唯一索引必须与编译模板一致。差异索引以 `pragma_index_list` 和 `pragma_index_xinfo` 校验为普通非唯一、非 partial、非表达式且引用已知列。另建合成索引变体并用真实 DAO 完成读写回归。 |
| 额外业务列、新约束/触发器/视图、无法解释的索引或处理器 ID，或 `minClient` 高于当前安装 | 保留原库、提示升级。目录签名不能扩充当前二进制可执行的操作集合。                                                                                                                                             |

实现“普通索引差异”时将上表的非唯一索引单独投影后对其余对象生成同一规则的摘要。内置模板从 Task 1 的两份 v30 变体计算参考摘要。端口、启用状态、日志数和凭据等行值始终不参与匹配。测试必须覆盖签名明确批准新索引后接受、同样签名却多出未知列仍拒绝、拒绝错误的 `minClient`、下次离线从缓存成功及同步/恢复入口不再停在硬编码 v30 比较上。

在启动尝试中，Rust 先查内置规则和验签成功的本机缓存。读到完整文件但仍无法识别时，释放 SQLite 事务和文件句柄，再对 KR 进行一次限时检查。首导加目标初始化共同使用同一个尝试计数。如果更新后的规则能处理该格式，就在同一次启动重新打开源、重读版本与结构并进入备份步骤。没有匹配时留在恢复页。磁盘、锁和损坏错误直接走对应本地处理。用户点击重新检查会启动一次新尝试。请求使用 `proxy::http_client::no_redirect_for_url(CATALOG_URL)`，4 秒总超时，只接受该 HTTPS 来源的 200，边读边检查总长度不超过 256 KiB。缓存用 `config::device_dir()/database-compatibility/catalog-v1.json`。磁盘锁内重新验签现有缓存，只有修订号更高才用 `config::atomic_write_private` 替换。同号相同载荷幂等，同号不同载荷拒绝。每次使用缓存前再次验签。签名失败、磁盘错误、下载超时均保留已验证缓存并继续使用内置规则。日志只记录修订号、结果类别和耗时。

4. 重跑两组测试，并补一个离线启动验收。内置 v30 和曾成功缓存的新规则均可打开对应样本。一条声称能处理多余字段但超出编译处理器写入能力的签名规则仍保留原库。签名端用 `pnpm exec tauri signer generate --ci --write-keys "$test_dir/key" --password ''` 在临时目录生成测试密钥，再用 `signer sign --private-key-path "$test_dir/key" --password '' --app-version 1.0.0` 签测试 JSON。测试命令屏蔽实际 CI 签名环境变量并将密钥生成输出重定向到本地。发布时从私有构建环境取得签名能力，KR 只接收公开字节、公钥信息和签名。
5. 提交 `feat(database): verify and cache signed compatibility catalogs`。仅暂存本任务列出的文件和新增夹具。

### Task 7: KR 下载站、版本发布与旧版首次升级

**文件**

- 新建 `deploy/cr-switch-download/publish.py`、`deploy/cr-switch-download/test_publish.py`、`deploy/cr-switch-download/Caddyfile`。参考 `deploy/desktop-distribution/publish.py:121` 的同盘暂存、fsync 和原子指针切换。
- 修改 `scripts/packages/release.py:140`、`.github/workflows/cr-switch-packages.yml:125`。新建单独的私有规则发布入口 `.github/workflows/cr-switch-schema-catalog.yml`。安装包发布和数据库规则发布各自有版本和发布锁。
- 修改 `src-tauri/tauri.conf.json:62`、`src/lib/crSwitch.ts:6`、`tests/config/crSwitchPolicy.test.ts:92`、`tests/components/DatabaseUpgrade.manualRelease.test.tsx` 和 `tests/components/AboutSection.update.test.tsx:38`。核对 `src/components/settings/AboutSection.tsx`、`src/components/shell/NewLayoutDialog.tsx` 和 Rust 启动错误中的下载入口。

1. 编写 `test_missing_asset_keeps_previous_application_current`、`test_catalog_revision_is_independent_of_app_release`、`test_public_assets_match_the_signed_private_build`、`test_duplicate_publication_is_idempotent`。在临时目录用合成构建产物测试错误摘要、签名版本、文件名、缺包、同修订不同内容、并发发布和发布中断。用 Vitest 断言客户端更新端点为 `https://cr-switch-download.cloudrelay.cn/latest.json`，手动下载入口为该域名首页，候选更新继续执行现有用户确认及签名检查。
2. 运行 `python3 -B -m unittest discover -s deploy/cr-switch-download -p 'test_*.py'` 和 `pnpm test:unit tests/config/crSwitchPolicy.test.ts tests/components/DatabaseUpgrade.manualRelease.test.tsx`。预期新发布测试报缺模块，客户端仍使用私库下载 URL 的断言失败。
3. 私有流水线沿用一次成功的 CRS 跨平台构建及现有公钥。用 `sign_package` 为 `UPDATE_PACKAGES` 和 `OTHER_PACKAGES` 的每个唯一文件生成 detached 签名，并校验签名中的安装版本。补齐便携 ZIP、macOS DMG/ZIP 的签名。建立含名称、平台、架构、安装版本、字节长度、SHA-256 和签名的下载清单。签署清单原始字节。把已签更新包 URL 写入 Tauri `latest.json`，保留 `requireSignedVersion: true` 与已有平台别名。手动下载页列出对应安装类型、架构和校验资料。安装版本取 `release_version()`，Git 标签作为来源信息另存。旧 CRS 的下载按钮仍指向旧地址，首次切换需要向用户提供 KR 首页。装上兼容版后，应用内更新和恢复页均使用 KR。

   在 `release.py` 用现有 `digest` 和 `sign_package` 生成不可变文件集。调用顺序为同一工作流的 `collect_packages`，再运行下面的步骤。把签名写进 Tauri 平台映射及下载清单，并签署下载清单。若同一安装版本已有不可变文件集，校对完整的 SHA-256 清单，一致时复用，不同则保留原发布并报告版本冲突。

   ```python
   import hashlib
   import json

   def signed_file_set(assets, version, public_key):
       names = sorted({f"CR-Switch-v{version}-{suffix}"
                       for suffix in (*UPDATE_PACKAGES.values(), *OTHER_PACKAGES)})
       hashes = {}
       files = {}
       for name in names:
           path = assets / name
           if path.is_symlink() or not path.is_file():
               raise ValueError(f"Missing regular package {name}")
           hashes[name] = digest(path)
           files[name] = {
               "size": path.stat().st_size,
               "sha256": hashes[name],
               "signature": sign_package(path, version, public_key),
           }
       encoded = json.dumps(hashes, sort_keys=True, separators=(",", ":")).encode()
       build_id = hashlib.sha256(encoded).hexdigest()[:16]
       origin = "https://cr-switch-download.cloudrelay.cn"
       for name, info in files.items():
           info["url"] = f"{origin}/files/apps/{version}-{build_id}/{name}"
       return f"{version}-{build_id}", files
   ```

   公共接口固定如下。规则发布和应用发布分别切换当前指针，新的客户端从第一次启动就能离线识别内置 v30。

   | URL                                     | 内容与发布约束                                         |
   | --------------------------------------- | ------------------------------------------------------ |
   | `/`                                     | 当前应用下载页，可匿名列出安装版本和各平台文件         |
   | `/latest.json`                          | Tauri 自动更新清单，平台下载 URL 固定到不可变目录      |
   | `/database/compatibility-v1.json`       | 同一次请求获得签名与规则原始字节，独立递增修订号       |
   | `/files/apps/<version>-<build-id>/…`    | 安装包、对应 detached 签名、下载清单及签名、SHA256SUMS |
   | `/files/database/<revision>-<digest>/…` | 留存已验签的兼容目录版本，便于独立重验与归档           |

   `publish.py` 提供 `stage-app`、`stage-catalog` 和 `promote` 操作。发布锁内对候选快照重新校验，强制固定文件集合和路径布局，路径组件限制在发布根目录，发布材料来自私有 CI 的已验签产物。将完整文件目录先发布到 `files`，生成含页面/清单的一致快照，fsync 文件和父目录后切换 `.app-current` 或 `.catalog-current`。用于原子切换的核心代码如下。调用处持有相应发布锁，`published` 已核验并位于本产品 `.snapshots` 下。

```python
import os
from pathlib import Path

def switch_current(root: Path, pointer: str, published: Path) -> None:
    allowed = {".app-current", ".catalog-current"}
    if pointer not in allowed or published.parent != root / ".snapshots":
        raise ValueError("invalid release pointer")
    candidate = root / (pointer + ".next")
    candidate.unlink(missing_ok=True)
    candidate.symlink_to(published.relative_to(root), target_is_directory=True)
    os.replace(candidate, root / pointer)
    directory = os.open(root, os.O_RDONLY | os.O_DIRECTORY)
    try:
        os.fsync(directory)
    finally:
        os.close(directory)
```

在已核实的 KR 静态站点根目录部署 CRS 站点。历史设备方案使用 `/mnt/data/cloudrelay-app-mirror/public`，部署前从现网 Caddy 的加载入口确认实际根目录，在独立 vhost 安装下列配置。只有四条用户可见路由，返回页面由静态发布物提供。

```caddyfile
cr-switch-download.cloudrelay.cn {
    root * /mnt/data/cloudrelay-app-mirror/public/cr-switch

    @catalog path /database/compatibility-v1.json
    handle @catalog {
        header Cache-Control "no-cache"
        rewrite * /.catalog-current/compatibility-v1.json
        file_server
    }
    @manifest path /latest.json
    handle @manifest {
        header Cache-Control "no-cache"
        rewrite * /.app-current/latest.json
        file_server
    }
    @homepage path /
    handle @homepage {
        header Cache-Control "no-cache"
        rewrite * /.app-current/index.html
        file_server
    }
    handle /files/* {
        header Cache-Control "public, max-age=31536000, immutable"
        file_server
    }
    handle {
        respond 404
    }
}
```

私有构建把签名材料送入 KR 独立暂存位置，受限发布账户只负责该产品目录。不把仓库凭据、签名私钥或源代码放进对外目录。恢复规则版本时发布一个修订号更高、内容回到最后有效规则的签名清单。恢复下载服务时可将指针切回上一个已验证快照。已安装的新客户端仍由现有 Tauri 版本比较控制升级。4. 重跑服务与客户端测试。用临时站点验证匿名首页、两个独立清单、不可变路径和带 `Range: bytes=0-31` 的 GET。完整下载样本、复验 SHA-256/签名及签名版本。发布规则后应用清单字节保持原值，发布新包后规则修订保持原值。错误候选导致两个当前快照均可读取。执行实际部署时先备份当前 vhost 配置、核对既有站点和发布指针，验证整份 Caddy 配置后 reload。从站外分别用公共 DNS 和固定源站 IP 验证证书。部署记录保留版本、修订号、构建提交、摘要及验证时间。5. 提交 `feat(release): distribute CRS packages and catalogs from KR`。将私有构建、暂存校验和 KR 公开读服务分别验收。网络部署属于实施阶段。

### Task 8: 用隔离的 Windows 用户和 Linux 测试目录验收启动全过程

**改动文件**

- 在 `src-tauri/src/cc_profile.rs` 的测试模块和 Task 1 的 v30 测试模块增加真实入口用例。扩展 `tests/integration/databaseRecoveryStartup.test.tsx` 及 `tests/components/SwitchModePanel.test.tsx` 的系统验收断言。用 `src-tauri/src/database/fixtures/upstream-4.0.46-v30.sql` 生成合成空库，再填测试专用行。可把下方跨平台夹具脚本放在 `scripts/packages/test_db_compatibility_fixture.py`，让 Windows GUI 与 Linux 命令使用同一批合成数据。
- 候选包取自本次实现的构建。Windows 主验收运行实际 `cr-switch.exe`，保留同包的 `gateway/` 和便携标记。用一个干净 Windows Sandbox 或专用测试用户运行。`CC_SWITCH_TEST_HOME` 隔离数据库、CC 源目录和客户端 home。Tauri 的 `app_paths.json`、注册表、单实例锁和 WebView2 配置另由干净 Windows 用户隔离。实际操作期间只启停这一份测试程序。

**第 1 步　准备可断言的入口用例和夹具。** 首次导入用 `<临时 home>/.cc-switch/cc-switch.db`，已有 CRS 库用 `<另一临时 home>/.cr-switch/cc-switch.db`。v30 测试走实际导入/启动预检/正常存取/退出路径，第二次 launch 校验幂等。源权属不明、已有证明的 CRS 接管、多个客户端只确认一个各自成例。配置覆盖测试使用该测试用户的 `com.cloudrelay.crswitch/app_paths.json` 和独立目录，随后清除该测试用户的覆盖。保留原用例的 `BEGIN IMMEDIATE` 与 WAL 场景，另用 DELETE journal 的 `BEGIN EXCLUSIVE` 模拟阻塞读取。原始源库与未 checkpoint 的 WAL 由静态隔离夹具分别比较字节。仍在运行且有写事务的上游则比较已提交值，并确认未提交值没有进入快照。

下方脚本可作为 GUI 验收的完整夹具入口。正式的 Rust 全量保真测试还需覆盖表、索引、约束、触发器及各表业务数据，GUI 重点验证看得见且可重复读取的哨兵。模拟客户端地址仅使用保留示例域名，不加入有效凭据。

```python
"""Create or inspect a synthetic CC Switch v30 database for a startup smoke test."""
import argparse
import json
from pathlib import Path
import sqlite3

FIXTURE = (Path(__file__).resolve().parents[2] / "src-tauri/src/database/fixtures"
           / "upstream-4.0.46-v30.sql")
APPS = ("claude", "codex", "gemini", "grokbuild", "agy")
LIVE_BACKUPS = [
    ("claude", json.dumps({"env": {"ANTHROPIC_BASE_URL": "https://cc.example.invalid",
                                   "ANTHROPIC_AUTH_TOKEN": "fixture-cc-only"}}),
     "2026-01-01T00:00:00Z"),
    ("codex", json.dumps({"auth": {"OPENAI_API_KEY": "fixture-codex-only"},
                         "config": 'model_provider = "synthetic-old"\n'}),
     "2026-01-02T00:00:00Z"),
]


def seed(path: Path) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("xb"):
        pass
    db = sqlite3.connect(path)
    try:
        db.executescript(FIXTURE.read_text(encoding="utf-8"))
        with db:
            db.executemany(
                "INSERT INTO proxy_config(app_type,proxy_enabled,enabled,listen_port) VALUES(?,?,?,?)",
                [(a, int(a in ("claude", "codex")), int(a in ("claude", "codex")), 15721)
                 for a in APPS],
            )
            config = json.dumps({"env": {"ANTHROPIC_BASE_URL": "https://probe.example.invalid",
                                         "ANTHROPIC_AUTH_TOKEN": "fixture-only"}})
            db.execute("INSERT INTO providers(id,app_type,name,settings_config) VALUES(?,?,?,?)",
                       ("gui-synthetic", "claude", "GUI Synthetic", config))
            db.execute("INSERT INTO provider_endpoints(provider_id,app_type,url) VALUES(?,?,?)",
                       ("gui-synthetic", "claude", "https://probe.example.invalid"))
            db.executemany("INSERT INTO proxy_live_backup(app_type,original_config,backed_up_at) "
                           "VALUES(?,?,?)", LIVE_BACKUPS)
            db.execute("INSERT INTO settings(key,value) VALUES(?,?)",
                       ("gui-synthetic-marker", "v30-中文"))
    finally:
        db.close()


def verify(path: Path) -> None:
    db = sqlite3.connect(path.resolve().as_uri() + "?mode=ro", uri=True)
    try:
        assert db.execute("PRAGMA user_version").fetchone() == (30,)
        assert db.execute("PRAGMA quick_check").fetchall() == [("ok",)]
        assert db.execute("PRAGMA foreign_key_check").fetchall() == []
        assert db.execute("SELECT name FROM providers WHERE id=? AND app_type=?",
                          ("gui-synthetic", "claude")).fetchone() == ("GUI Synthetic",)
        assert db.execute("SELECT url FROM provider_endpoints WHERE provider_id=? AND app_type=?",
                          ("gui-synthetic", "claude")).fetchall() == [("https://probe.example.invalid",)]
        assert db.execute("SELECT value FROM settings WHERE key=?",
                          ("gui-synthetic-marker",)).fetchone() == ("v30-中文",)
        preserved = db.execute("SELECT app_type,original_config,backed_up_at FROM proxy_live_backup "
                               "WHERE app_type IN ('claude','codex') ORDER BY app_type").fetchall()
        assert preserved == LIVE_BACKUPS, preserved
        actual = set(db.execute("SELECT app_type FROM proxy_config"))
        assert actual == {(name,) for name in APPS}, actual
    finally:
        db.close()


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("action", choices=("seed", "verify"))
    parser.add_argument("database", type=Path)
    args = parser.parse_args()
    (seed if args.action == "seed" else verify)(args.database)
```

**第 2 步　记录基准失败。** 用上述工具分别生成首导与已有库的 v30 输入，通过 Task 1 的可信 DDL 验证真实结构。对 `5178e708` 的单独基准构建执行这两个启动案例，会出现 v30 / v29 拦截。对 `PRAGMA user_version=30` 但只有无关表的负例，候选版本和基准都应该保护源文件。候选应显示原因并允许重新检查。记录两处路径、错误类别、能否进入正常页、业务数据哨兵和规则请求次数。通过 mock transport 或测试网络观察指定规则 GET，区分其他正常启动流量。

**第 3 步　制作并运行候选。** 在项目实际依赖已安装的环境生成 renderer 并构建候选（或使用此提交对应的 CI 便携包），将验收过程固定到同一提交。后端测试用临时 home 和已经缓存的依赖。入口测试应让首导和已有 CRS v30 走同一格式鉴定，成功后检查原 version、AGY 行、业务对象和已验证备份。实际 GUI 的首次启动环境在 Windows 专用用户中这样准备。`CRS_GUI_EXE` 是待验收候选包中实际 `cr-switch.exe` 的绝对路径，运行仓库自带的创建夹具工具，不改变系统级变量。

```powershell
$fixtureTool = Join-Path (Get-Location) 'scripts/packages/test_db_compatibility_fixture.py'
$candidate = (Resolve-Path -LiteralPath $env:CRS_GUI_EXE -ErrorAction Stop).Path
$runRoot = Join-Path ([System.IO.Path]::GetTempPath()) ('crs-v30-' + [guid]::NewGuid())
$caseRoot = Join-Path $runRoot 'first-import'
$legacy = Join-Path $caseRoot '.cc-switch/cc-switch.db'
$current = Join-Path $caseRoot '.cr-switch/cc-switch.db'
$env:CC_SWITCH_TEST_HOME = $caseRoot
py -3 $fixtureTool seed $legacy
if ($LASTEXITCODE -ne 0) { throw 'Could not create the isolated fixture' }
$sourceHash = (Get-FileHash -Algorithm SHA256 -LiteralPath $legacy).Hash
$running = Start-Process -FilePath $candidate -PassThru
```

检查主窗口显示候选应用版本、合成供应商、恢复成功提示和对应客户端的待确认说明。退出时使用该测试程序的退出动作，在进程已退出且未手动接管的情况下运行以下校验。随后再启动同一数据库，确认相同数据、v30 标记、模式归属及第二次启动行为。

```powershell
if (-not $running.WaitForExit(30000)) { throw 'Exit the candidate before verifying the fixture' }
py -3 $fixtureTool verify $legacy
if ($LASTEXITCODE -ne 0) { throw 'Source data check failed' }
py -3 $fixtureTool verify $current
if ($LASTEXITCODE -ne 0) { throw 'Imported data check failed' }
if ((Get-FileHash -Algorithm SHA256 -LiteralPath $legacy).Hash -ne $sourceHash) {
    throw 'The candidate changed the source database'
}
```

已有 CRS 旧副本和上游共存的测试必须在同一个新 home 中同时建立两份数据库。把上游的供应商名改成另一枚哨兵。如果启动时误将上游覆盖到已有 CRS 数据库，验证就会失败。这个 home 初始没有 CRS 实例收据或本机接管认领。

```powershell
$caseRoot = Join-Path $runRoot 'existing'
$env:CC_SWITCH_TEST_HOME = $caseRoot
$legacy = Join-Path $caseRoot '.cc-switch/cc-switch.db'
$current = Join-Path $caseRoot '.cr-switch/cc-switch.db'
py -3 $fixtureTool seed $current
if ($LASTEXITCODE -ne 0) { throw 'Could not seed the existing CRS database' }
py -3 $fixtureTool seed $legacy
if ($LASTEXITCODE -ne 0) { throw 'Could not seed the coexisting CC database' }
@'
import sqlite3, sys
with sqlite3.connect(sys.argv[1]) as db:
    db.execute("UPDATE providers SET name=? WHERE id=? AND app_type=?",
               ("CC source only", "gui-synthetic", "claude"))
'@ | py -3 - $legacy
if ($LASTEXITCODE -ne 0) { throw 'Could not distinguish the CC source' }
$sourceHash = (Get-FileHash -Algorithm SHA256 -LiteralPath $legacy).Hash
```

在该 home 的 `.claude/settings.json`、`.codex/config.toml` 和 `.codex/auth.json` 准备有效合成客户端配置。在启动、打开供应商页、退出及二次启动的前后逐项核对 Claude 的 `ANTHROPIC_BASE_URL`、代理令牌和 Codex 的 `model_provider`、对应 provider 的 `base_url`、认证及接管状态，并检查两条 `proxy_live_backup` 原文/时间以及上游源文件哈希。若额外使用整文件哈希，先预置当前构建例行添加的 Codex 压缩默认值并确认稳定。调用 `verify $current` 后，通过原有路由确认流程仅启用 Claude。确认 Claude 的路由契约生效、Codex 的代理字段及原始备份不变，再次启动仍只认领 Claude。另测启用失败仍提示待确认。便携标记与独立覆盖目录分别代表版型和数据归属，按测试用户的实际路径分别验证。

**第 4 步　完成失败、离线和基线验收。**

| 场景                             | 通过条件                                                                                                                                                                                                                                                                                         |
| -------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| 新装及历史 v29                   | 新目录建立 v29。已有 v29 延续现有建表和迁移结果。二者不因兼容规则服务器不可达而阻断。                                                                                                                                                                                                            |
| 已验证上游 v30，首次导入及已有库 | 单独断网并消除已获取新规则的测试缓存，先验内置 v30。保留 v30 标记、五行代理配置、业务行和关系。第二次启动仍成功。重复导入不覆盖目标已有手工编辑。                                                                                                                                                |
| 结构不同的 v30 及更高未知版本    | 在副本改 `proxy_config` 的要求约束或建完全无关表，另造 v31。已提交源内容、已有目标库和既有备份都可恢复。尚未发布的首导目标不得出现正式半成品。出现相应结构原因、真实源/目标和下载/联系动作。首次不匹配最多刷新一次，手动重试再最多一次。签名错误、低于已验签缓存的修订号、网络不通时原文件仍在。 |
| 被占用、无权读写或备份失败       | 除 WAL 正常并发样例外覆盖排他锁。权限/磁盘用受控错误注入或隔离卷。对话提示与操作原因一致，外部释放锁/恢复权限/释放空间再点重试即可。没有诊断数据发往 KR。                                                                                                                                        |
| 仅显式接管                       | 正常 App 可以读写 DB，并提醒哪些客户端等待确认。切换应用、查看 provider、点击下载/退出均不触发接管。一个客户端的启用成功、启用失败、重新启动各自验证实际客户端文件、本地认领和其余客户端。                                                                                                       |

Linux 运行同一批入口和前端用例，同时覆盖内置、缓存、网络错误和手动重查。计划执行时再创建临时目录。构建缓存 `/tmp/cr-switch-model-parameters-target.NNTwmeQm` 已在本机验证有测试可执行文件。需要针对本次提交重新编译。其他机器设置自己的 `CARGO_TARGET_DIR` 或使用默认缓存。

```bash
export CC_SWITCH_TEST_HOME="$(mktemp -d -t crs-v30-ci.XXXXXXXX)"
if test -d /tmp/cr-switch-model-parameters-target.NNTwmeQm/debug/deps; then
  export CARGO_TARGET_DIR=/tmp/cr-switch-model-parameters-target.NNTwmeQm
fi
cargo nextest run --locked --offline --manifest-path src-tauri/Cargo.toml --profile ci --lib \
  -E 'test(cc_profile::tests::) | test(schema_reference_) | test(schema_compat_) | test(schema_admission_) | test(schema_ownership_) | test(signed_catalog_) | test(catalog_rejects_invalid_) | test(catalog_refresh_keeps_) | test(v30) | test(future_version) | test(restore_rejects_future_schema) | test(init_status::tests::)'
pnpm test:unit --project=jsdom tests/components/DatabaseUpgrade.manualRelease.test.tsx \
  tests/integration/databaseRecoveryStartup.test.tsx tests/components/SwitchModePanel.test.tsx \
  tests/integration/App.test.tsx tests/components/AboutSection.update.test.tsx
pnpm typecheck
git diff --check
```

记录 Windows 候选提交、版本、测试路径类别及每个案例的结果，以及 Linux 实际发现/通过/跳过数量。服务端域名、证书、更新包和签名清单的发布验收使用独立的部署任务。本节端到端运行用本地内置规则和可控制的测试响应。候选尚未部署时应保留实际状态。

**第 5 步　提交夹具与验收测试。** 检查脚本仅处理明确传入的夹具路径，产生的 SQLite 文件、截图和日志留在测试临时目录。暂存本任务的脚本与测试，提交 `test(database): cover isolated v30 startup and profile recovery`。交付前核对两个入口、离线 v30、未知格式零破坏、重试和逐个客户端确认均有实际执行结果。

## KR 上线与回退验收

这些命令在实施阶段发布到 KR 后运行。`catalog-v1.public.key` 指 CI 从客户端内置公钥导出的 Minisign 文本公钥。`verify-public` 是 Task 6 在 `schema_catalog.py` 中实现的只读子命令，它解码信封、验证签名、检查用途/格式，并打印修订号和规则数。`--candidate-version` 使用本次安装包的实际安装版本。

```bash
download_origin=https://cr-switch-download.cloudrelay.cn
delivery_check=$(mktemp -d)
candidate_version=$(python3 -c 'import json; print(json.load(open("package.json"))["version"])')
python3 - "$delivery_check/catalog-v1.public.key" <<'PYKEY'
import base64, json, pathlib, sys
config = json.loads(pathlib.Path("src-tauri/tauri.conf.json").read_text())
key = config["plugins"]["updater"]["pubkey"]
pathlib.Path(sys.argv[1]).write_bytes(base64.b64decode(key, validate=True))
PYKEY
dig +short cr-switch-download.cloudrelay.cn A
curl --fail --silent --show-error --resolve cr-switch-download.cloudrelay.cn:443:156.9.149.102 \
  --output "$delivery_check/index.html" "$download_origin/"
curl --fail --silent --show-error --output "$delivery_check/latest.json" "$download_origin/latest.json"
curl --fail --silent --show-error --output "$delivery_check/catalog.json" \
  "$download_origin/database/compatibility-v1.json"
python3 scripts/packages/schema_catalog.py verify-public \
  --envelope "$delivery_check/catalog.json" --public-key "$delivery_check/catalog-v1.public.key" \
  --candidate-version "$candidate_version"
```

检查 `latest.json` 时要求平台集合与 `scripts/packages/release.py::UPDATE_PACKAGES` 及其既有别名一致。每个唯一 URL 解析到固定的同域 `/files/apps/` 路径，版本取本次构建值，签名可用内置公钥验证。每个包从外网执行一次 Range GET，至少完整下载每种不同安装文件并校验签名、长度及 SHA-256。对比私有构建的签名产物清单。安装包和规则信封都通过后记录两个当前指针及修订号。再从安装版发起一次手动检查，确认候选版本与签名版本相同，用户点击后才安装。便携版通过 KR 首页获取对应 ZIP。

私有发布任务以不同权限完成签名与传输。首次部署核对 `ssh -G kr` 的地址、SSH 主机指纹、Caddy 实际加载的配置文件，以及站点根目录权限。对现场整份配置先运行 `caddy validate --config <已核实的主配置路径> --adapter caddyfile`，然后由既有服务管理器加载。回退演练在隔离的发布根目录中故意提供一份摘要错误的安装包及一份同号不同内容的规则清单，分别确认网页/更新清单和最后可用规则仍对应上一快照。单独在 Windows MSI 和便携版各验证一次手动引导。首次获得新客户端的用户可以直接访问本域名，无须访问私有 GitHub 仓库。

## 制定计划时已验证

- 从两份固定 SHA-256 的隔离发行素材生成纯 DDL 文件，两份文件摘要均符合 Task 1。在内存重放后验证 v29 的 CHECK 拒绝 `agy`，已验证 v30 的两种端口默认值均可保留第五行及其自定义参数。增加未登记索引后指纹改变。
- 运行现有恢复页组件测试，1 项通过。运行原有静态发布器在临时目录中的单测，2 项通过。编译并运行了 Task 6 文中的 Rust 验签代码，Tauri 临时测试密钥签出的信封通过校验，改动已签载荷后被拒绝。
- 已在临时目录实际运行 Task 8 的跨平台 Python 夹具。创建 v30 库后验证了 5 行代理、2 条接管备份以及关联供应商数据。用户现场的数据库内容和来源仍由新客户端本地判断。当前验证的是隔离样本、本地测试和公共 DNS。实施验收需要记录 Windows GUI、候选安装包、KR HTTPS 和签名规则的实际结果。
