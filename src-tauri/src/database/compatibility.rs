//! Fingerprints are computed only from persistent SQLite schema objects.
pub(crate) mod source_snapshot;

use super::{compat_catalog::CatalogRules, Database, SCHEMA_VERSION};
use rusqlite::Connection;
use sha2::{Digest, Sha256};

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

// Fresh upstream and CRS databases, followed by the verified upstream upgrade path.
const V30_IDS: [&str; 3] = [
    "9d579b6a11ae8e57c887ca5e21aa93da80963ca81f5b534e5c880b9a52411f49",
    "8a6f6412317e41de0ce7c698bdf936e53b3551fa4af63419c066f1862a38a06e",
    "2785ed427d48a4913c1eb5d4deccdda9adaea4a4c7fd0791e6511d16c9f7feb1",
];

// The same schemas after removing only ordinary non-unique query indexes.
const ADAPTER_LAYOUT_IDS: [&str; 3] = [
    "288752287c4d3738deb690791e6904511666fa1ae1d324056ad4efee93dee5e2",
    "6c286f4b7e076c8065973eceb53483de269fb5ba4a6deba34ece014397b2fe96",
    "878c73c25af9a3761e8087a1fb0e68b6b16b662094dd52499766520f8048a407",
];

fn object_digest(conn: &Connection, omit_plain_indexes: bool) -> rusqlite::Result<String> {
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
    let mut digest = Sha256::new();
    digest.update(b"CRS-SQLITE-SCHEMA-1\0");
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let kind: String = row.get(0)?;
        let name: String = row.get(1)?;
        let table: String = row.get(2)?;
        let sql: String = row.get(3)?;
        if omit_plain_indexes
            && kind == "index"
            && !sql.is_empty()
            && index_check.query_row([&table, &name], |r| r.get::<_, bool>(0))?
        {
            continue;
        }
        for value in [kind, name, table, sql] {
            digest.update((value.len() as u64).to_be_bytes());
            digest.update(value.as_bytes());
        }
    }
    Ok(format!("{:x}", digest.finalize()))
}

pub(crate) fn schema_id(conn: &Connection) -> rusqlite::Result<String> {
    object_digest(conn, false)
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
                if ADAPTER_LAYOUT_IDS.contains(&object_digest(conn, true)?.as_str()) =>
            {
                return Ok(SchemaDisposition::Compatible(adapter));
            }
            _ => {}
        }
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
