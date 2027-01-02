//! Fingerprints are computed only from persistent SQLite schema objects.
pub(crate) mod source_snapshot;

use super::{compat_catalog::CatalogRules, Database, SCHEMA_VERSION};
use regex::Regex;
use rusqlite::Connection;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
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

// Release layouts with the column declarations of historically migrated tables
// ordered by name. SQLite appends ALTER TABLE columns and quotes their names.
const V30_UPGRADED_LAYOUT_IDS: [&str; 2] = [
    "1bfc153f9d2d9e94dbff6e936c0f102a308ae7c4b661da7776769e5968ed7f97",
    "df103bacbbbbff5181446c83a55c1a0e01916a5b457200417b4466d2518287ff",
];

// Same two release schemas after removing only ordinary non-unique query indexes.
const ADAPTER_LAYOUT_IDS: [&str; 2] = [
    "288752287c4d3738deb690791e6904511666fa1ae1d324056ad4efee93dee5e2",
    "6c286f4b7e076c8065973eceb53483de269fb5ba4a6deba34ece014397b2fe96",
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Fingerprint {
    Exact,
    WithoutPlainIndexes,
    AdditiveV30,
}

struct V30Layout {
    tables: HashSet<String>,
    indexes: HashSet<String>,
    extensible_columns: HashMap<String, HashSet<String>>,
}

impl V30Layout {
    fn load() -> rusqlite::Result<Self> {
        let db = Connection::open_in_memory()?;
        db.execute_batch(include_str!("fixtures/upstream-4.0.46-v30.sql"))?;
        let objects = |kind: &str| {
            let mut stmt = db.prepare("SELECT name FROM sqlite_schema WHERE type=?1")?;
            let rows = stmt.query_map([kind], |row| row.get(0))?;
            rows.collect::<rusqlite::Result<HashSet<_>>>()
        };
        let mut columns = db.prepare("SELECT name FROM pragma_table_xinfo(?1,'main')")?;
        let mut extensible_columns = HashMap::new();
        // Both DAOs insert named columns and update existing rows in place.
        for table in ["mcp_servers", "skills"] {
            let rows = columns.query_map([table], |row| row.get(0))?;
            extensible_columns.insert(table.to_owned(), rows.collect::<rusqlite::Result<_>>()?);
        }
        Ok(Self {
            tables: objects("table")?,
            indexes: objects("index")?,
            extensible_columns,
        })
    }
}

static V30_LAYOUT: LazyLock<V30Layout> =
    LazyLock::new(|| V30Layout::load().expect("valid bundled v30 schema"));

// Only literal defaults and ordinary storage types can be ignored by the DAO.
// Required columns must supply a non-NULL default for inserts from this client.
static OPTIONAL_COLUMN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)\A(?:BLOB|BOOLEAN|INTEGER|NUMERIC|REAL|TEXT)",
        r"(?:\s+DEFAULT\s+NULL|(?:\s+NOT\s+NULL)?\s+DEFAULT\s+",
        r"(?:TRUE|FALSE|[+-]?[0-9]+(?:\.[0-9]+)?|'(?:[^']|'')*'|X'(?:[0-9a-f]{2})*'))?\z",
    ))
    .expect("valid optional column pattern")
});

static STRING_OR_COMMA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"'(?:[^']|'')*'|,").expect("valid column separator pattern"));

/// These five tables use named columns and have simple, comma-free column
/// definitions. Keep each declaration verbatim, including its constraints and
/// default, and keep the sole table-level constraint in its original order.
fn normalized_v30_table_sql(
    name: &str,
    sql: &str,
    extensible_columns: Option<&HashSet<String>>,
) -> Option<String> {
    let composite_key = match name {
        "skill_repos" => "PRIMARY KEY (owner, name)",
        "mcp_servers" | "skills" | "proxy_request_logs" | "session_log_sync" => "",
        _ => return None,
    };
    let (header, body) = sql.split_once('(')?;
    let declared_name = header.trim_end().strip_prefix("CREATE TABLE ")?;
    if declared_name != name && unquote_identifier(declared_name) != name {
        return None;
    }
    let mut body = body.strip_suffix(')')?.trim();
    if !composite_key.is_empty() {
        body = body
            .strip_suffix(composite_key)?
            .trim_end()
            .strip_suffix(',')?;
    }
    let mut start = 0;
    let mut columns = Vec::new();
    let ends = STRING_OR_COMMA
        .find_iter(body)
        .filter(|token| token.as_str() == ",")
        .map(|token| token.start())
        .chain(std::iter::once(body.len()));
    for end in ends {
        let definition = &body[start..end];
        start = end + 1;
        let (column, declaration) = definition
            .trim()
            .split_once(|character: char| character.is_ascii_whitespace())?;
        let column = unquote_identifier(column);
        if column.is_empty()
            || !column
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
        {
            return None;
        }
        let declaration = declaration.trim();
        if let Some(known) = extensible_columns {
            if !known.contains(column) {
                if matches!(column, "rowid" | "_rowid_" | "oid")
                    || !OPTIONAL_COLUMN.is_match(declaration)
                {
                    return None;
                }
                continue;
            }
        }
        // A local CR/CC Switch variant saved a nullable compression column.
        // Its contents stay in the database and in exported backups.
        if (name, column, declaration) != ("proxy_request_logs", "request_compression", "TEXT") {
            columns.push(format!("{column} {declaration}"));
        }
    }
    columns.sort_unstable();
    if !composite_key.is_empty() {
        columns.push(composite_key.to_owned());
    }
    Some(format!("CREATE TABLE {name} ({})", columns.join(", ")))
}

fn unquote_identifier(name: &str) -> &str {
    name.strip_prefix('"')
        .and_then(|quoted| quoted.strip_suffix('"'))
        .unwrap_or(name)
}

fn object_digest(conn: &Connection, fingerprint: Fingerprint) -> rusqlite::Result<String> {
    let mut stmt = conn.prepare(
        "SELECT type, name, tbl_name, coalesce(sql,'') FROM main.sqlite_schema
         WHERE NOT (type='table' AND name=tbl_name AND (
           (name='sqlite_stat1' AND sql='CREATE TABLE sqlite_stat1(tbl,idx,stat)') OR
           (name='sqlite_stat4' AND sql='CREATE TABLE sqlite_stat4(tbl,idx,neq,nlt,ndlt,sample)')))
         ORDER BY type COLLATE BINARY, name COLLATE BINARY, tbl_name COLLATE BINARY",
    )?;
    let mut index_check = conn.prepare(
        "SELECT EXISTS(SELECT 1 FROM pragma_index_list(?1,'main')
             WHERE name=?2 AND origin='c' AND [unique]=0 AND partial=0)
         AND NOT EXISTS(SELECT 1 FROM pragma_index_xinfo(?2,'main')
             WHERE key AND (cid<0 OR name IS NULL OR coll IS NULL OR upper(coll) NOT IN ('BINARY','NOCASE','RTRIM')))",
    )?;
    let baseline = (fingerprint == Fingerprint::AdditiveV30).then(|| &*V30_LAYOUT);
    let mut table_check = baseline
        .map(|_| {
            conn.prepare(
                "SELECT EXISTS(SELECT 1 FROM pragma_table_list(?1) WHERE [schema]='main' AND type='table')
                 AND NOT EXISTS(SELECT 1 FROM pragma_foreign_key_list(?1,'main'))
                 AND NOT EXISTS(SELECT 1 FROM pragma_table_xinfo(?1,'main') WHERE hidden!=0)",
            )
        })
        .transpose()?;
    let mut digest = Sha256::new();
    digest.update(b"CRS-SQLITE-SCHEMA-1\0");
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let kind: String = row.get(0)?;
        let name: String = row.get(1)?;
        let table: String = row.get(2)?;
        let mut sql: String = row.get(3)?;
        if kind == "index" {
            let standalone = baseline.is_some_and(|layout| !layout.tables.contains(&table));
            let optional_index = fingerprint == Fingerprint::WithoutPlainIndexes
                || baseline.is_some_and(|layout| !layout.indexes.contains(&name));
            // Implicit indexes of a new table constrain only that table. Its
            // declaration still has to pass the standalone table check below.
            if (standalone && sql.is_empty() && name.starts_with("sqlite_autoindex_"))
                || (optional_index
                    && !sql.is_empty()
                    && index_check.query_row([&table, &name], |r| r.get::<_, bool>(0))?)
            {
                continue;
            }
        }
        if kind == "table" {
            if let (Some(layout), Some(check)) = (baseline, table_check.as_mut()) {
                if !layout.tables.contains(&name)
                    && !name.starts_with("sqlite_")
                    && check.query_row([&name], |r| r.get::<_, bool>(0))?
                {
                    continue;
                }
                let columns = layout.extensible_columns.get(&name);
                if let Some(normalized) = normalized_v30_table_sql(&name, &sql, columns) {
                    sql = normalized;
                }
            }
        }
        for value in [kind, name, table, sql] {
            digest.update((value.len() as u64).to_be_bytes());
            digest.update(value.as_bytes());
        }
    }
    Ok(format!("{:x}", digest.finalize()))
}

pub(crate) fn schema_id(conn: &Connection) -> rusqlite::Result<String> {
    object_digest(conn, Fingerprint::Exact)
}

pub(crate) fn classify_snapshot_with_rules(
    conn: &Connection,
    rules: &CatalogRules,
) -> rusqlite::Result<SchemaDisposition> {
    let version: i32 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if (0..=SCHEMA_VERSION).contains(&version) {
        return Ok(SchemaDisposition::Native);
    }
    let id = schema_id(conn)?;
    if version == 30 && V30_IDS.contains(&id.as_str()) {
        return Ok(SchemaDisposition::Compatible(
            SchemaAdapter::AntigravityProxyV1,
        ));
    }
    if let Some(adapter) = rules.adapter_for(version, &id) {
        match adapter {
            SchemaAdapter::AntigravityProxyV1
                if ADAPTER_LAYOUT_IDS
                    .contains(&object_digest(conn, Fingerprint::WithoutPlainIndexes)?.as_str()) =>
            {
                return Ok(SchemaDisposition::Compatible(adapter));
            }
            _ => {}
        }
    }
    if version >= 30
        && V30_UPGRADED_LAYOUT_IDS
            .contains(&object_digest(conn, Fingerprint::AdditiveV30)?.as_str())
    {
        return Ok(SchemaDisposition::Compatible(
            SchemaAdapter::AntigravityProxyV1,
        ));
    }
    Ok(SchemaDisposition::Unsupported)
}

#[cfg(test)]
pub(crate) fn classify_snapshot(conn: &Connection) -> rusqlite::Result<SchemaDisposition> {
    classify_snapshot_with_rules(conn, &CatalogRules::default())
}

pub(crate) fn require_supported(
    conn: &Connection,
    rules: &CatalogRules,
) -> Result<SchemaDisposition, crate::error::AppError> {
    let disposition = classify_snapshot_with_rules(conn, rules)?;
    if disposition == SchemaDisposition::Unsupported {
        return Err(crate::error::AppError::Database(format!(
            "数据库版本过新或结构尚未验证（{}），请升级应用后再尝试。",
            Database::get_user_version(conn)?
        )));
    }
    Ok(disposition)
}

#[cfg(test)]
mod tests;
