//! Space used by tables, and index health: reads per index from MariaDB's user statistics
//! (`userstat`, `information_schema.INDEX_STATISTICS`), duplicate and redundant indexes, indexes a
//! foreign key needs. Read-only: the screen opens the ALTER TABLE in the editor, it never runs it.

use std::collections::HashMap;

use mysql_async::prelude::Queryable;
use mysql_async::{Pool, Row};
use serde::Serialize;

use crate::browse::ident;
use crate::error::{AppError, AppResult};

/// System schemas left out when no database is picked.
const SYSTEM: &str = "'mysql', 'information_schema', 'performance_schema', 'sys'";

#[derive(Debug, Serialize)]
pub struct TableSize {
    pub schema: String,
    pub name: String,
    pub engine: Option<String>,
    /// Estimate from the engine (InnoDB samples it).
    pub rows: u64,
    pub data: u64,
    pub index: u64,
    /// Allocated but unused (reclaimed by OPTIMIZE TABLE / a rebuild).
    pub free: u64,
}

/// Base and system-versioned tables of `schema`, or of every user database, largest first.
pub async fn sizes(pool: &Pool, schema: Option<&str>) -> AppResult<Vec<TableSize>> {
    let rows: Vec<Row> = pool
        .get_conn()
        .await?
        .exec(
            format!(
                "SELECT TABLE_SCHEMA, TABLE_NAME, ENGINE, IFNULL(TABLE_ROWS, 0), IFNULL(DATA_LENGTH, 0), IFNULL(INDEX_LENGTH, 0), IFNULL(DATA_FREE, 0)
                   FROM information_schema.TABLES
                  WHERE TABLE_TYPE IN ('BASE TABLE', 'SYSTEM VERSIONED')
                    AND (TABLE_SCHEMA = ? OR (? IS NULL AND TABLE_SCHEMA NOT IN ({SYSTEM})))
                  ORDER BY IFNULL(DATA_LENGTH, 0) + IFNULL(INDEX_LENGTH, 0) DESC, TABLE_SCHEMA, TABLE_NAME"
            ),
            (schema, schema),
        )
        .await?;
    Ok(rows
        .into_iter()
        .map(|mut r| TableSize {
            schema: r.take(0).unwrap_or_default(),
            name: r.take(1).unwrap_or_default(),
            engine: r.take(2).unwrap_or_default(),
            rows: r.take(3).unwrap_or_default(),
            data: r.take(4).unwrap_or_default(),
            index: r.take(5).unwrap_or_default(),
            free: r.take(6).unwrap_or_default(),
        })
        .collect())
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Index {
    pub schema: String,
    pub table: String,
    pub name: String,
    /// PRIMARY or UNIQUE: enforces a constraint, never suggested for removal.
    pub unique: bool,
    /// BTREE, HASH, FULLTEXT, SPATIAL, VECTOR…
    pub kind: String,
    /// `col`, `col(10)` for a prefix, `col DESC`.
    pub columns: Vec<String>,
    pub ignored: bool,
    /// The only index whose leading columns a foreign key uses: the server refuses to drop it.
    pub fk: bool,
    /// Rows read through it since user statistics were turned on; None when unknown (userstat off, MySQL).
    pub rows_read: Option<u64>,
    /// Another index of the table that makes this one useless (same columns, or starts with them).
    pub covered_by: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Health {
    /// MariaDB `userstat`: Some(false) = off (no read counts), None = MySQL.
    pub userstat: Option<bool>,
    /// IGNORED (MariaDB) / INVISIBLE (MySQL 8) exists: a safe step before dropping.
    pub can_ignore: bool,
    pub indexes: Vec<Index>,
}

pub async fn health(pool: &Pool, schema: Option<&str>, mariadb: bool, version: &str) -> AppResult<Health> {
    let mysql57 = !mariadb && !crate::db::version_at_least(version, (8, 0, 0));
    let ignored = if mariadb { "IGNORED = 'YES'" } else if mysql57 { "FALSE" } else { "IS_VISIBLE = 'NO'" };
    // MySQL 8 functional key parts: no column name, their expression instead.
    let column = if mariadb || mysql57 { "COLUMN_NAME" } else { "IFNULL(COLUMN_NAME, CONCAT('(', EXPRESSION, ')'))" };
    let mut conn = pool.get_conn().await?;
    type StatRow = (String, String, String, bool, String, Option<String>, Option<u32>, bool, bool);
    let rows: Vec<StatRow> = conn
        .exec(
            format!(
                "SELECT TABLE_SCHEMA, TABLE_NAME, INDEX_NAME, NON_UNIQUE = 0, INDEX_TYPE, {column}, SUB_PART,
                        IFNULL(COLLATION = 'D', 0), {ignored}
                   FROM information_schema.STATISTICS
                  WHERE TABLE_SCHEMA = ? OR (? IS NULL AND TABLE_SCHEMA NOT IN ({SYSTEM}))
                  ORDER BY TABLE_SCHEMA, TABLE_NAME, INDEX_NAME = 'PRIMARY' DESC, INDEX_NAME, SEQ_IN_INDEX"
            ),
            (schema, schema),
        )
        .await?;
    let mut indexes: Vec<Index> = Vec::new();
    for (s, t, name, unique, kind, col, sub, desc, ign) in rows {
        let mut c = col.map(|c| if c.starts_with('(') { c } else { ident(&c) }).unwrap_or_default();
        if let Some(n) = sub {
            c += &format!("({n})");
        }
        if desc {
            c += " DESC";
        }
        match indexes.last_mut() {
            Some(i) if i.schema == s && i.table == t && i.name == name => i.columns.push(c),
            _ => indexes.push(Index { schema: s, table: t, name, unique, kind, columns: vec![c], ignored: ign, fk: false, rows_read: None, covered_by: None }),
        }
    }

    // Foreign keys: the server keeps an index whose leading columns are the FK's.
    let rows: Vec<(String, String, String, String)> = conn
        .exec(
            format!(
                "SELECT TABLE_SCHEMA, TABLE_NAME, CONSTRAINT_NAME, COLUMN_NAME FROM information_schema.KEY_COLUMN_USAGE
                  WHERE REFERENCED_TABLE_NAME IS NOT NULL AND (TABLE_SCHEMA = ? OR (? IS NULL AND TABLE_SCHEMA NOT IN ({SYSTEM})))
                  ORDER BY TABLE_SCHEMA, TABLE_NAME, CONSTRAINT_NAME, ORDINAL_POSITION"
            ),
            (schema, schema),
        )
        .await?;
    let mut fks: HashMap<(String, String, String), Vec<String>> = HashMap::new();
    for (s, t, c, col) in rows {
        fks.entry((s, t, c)).or_default().push(ident(&col));
    }

    let userstat = if mariadb { Some(conn.query_first::<bool, _>("SELECT @@global.userstat").await?.unwrap_or(false)) } else { None };
    let mut reads: HashMap<(String, String, String), u64> = HashMap::new();
    if userstat == Some(true) {
        let rows: Vec<(String, String, String, u64)> = conn
            .exec(
                "SELECT TABLE_SCHEMA, TABLE_NAME, INDEX_NAME, ROWS_READ FROM information_schema.INDEX_STATISTICS
                  WHERE ? IS NULL OR TABLE_SCHEMA = ?",
                (schema, schema),
            )
            .await?;
        reads = rows.into_iter().map(|(s, t, i, n)| ((s, t, i), n)).collect();
    }

    // Per table: redundancy and FK needs. Indexes come sorted by schema and table.
    let mut start = 0;
    while start < indexes.len() {
        let end = start + indexes[start..].iter().take_while(|i| i.schema == indexes[start].schema && i.table == indexes[start].table).count();
        let table = &mut indexes[start..end];
        let cover = covered_by(table);
        for (i, c) in table.iter_mut().zip(cover) {
            i.covered_by = c;
        }
        let (s, t) = (table[0].schema.clone(), table[0].table.clone());
        for (_, cols) in fks.iter().filter(|((fs, ft, _), _)| *fs == s && *ft == t) {
            let users: Vec<usize> = (0..table.len()).filter(|&k| table[k].columns.starts_with(cols)).collect();
            if let [only] = users[..] {
                table[only].fk = true;
            }
        }
        if userstat == Some(true) {
            for i in table.iter_mut() {
                i.rows_read = Some(reads.get(&(i.schema.clone(), i.table.clone(), i.name.clone())).copied().unwrap_or(0));
            }
        }
        start = end;
    }

    Ok(Health { userstat, can_ignore: !mysql57, indexes })
}

/// For each index of one table, the index that makes it useless, if any:
/// - same columns and kind: the weaker one (plain < UNIQUE < PRIMARY; same rank: the later name);
/// - a plain BTREE index whose columns start another BTREE index's.
///
/// ponytail: `a(10)` is not seen as covered by `a`; conservative, misses a few prefix cases.
fn covered_by(idx: &[Index]) -> Vec<Option<String>> {
    let rank = |i: &Index| if i.name == "PRIMARY" { 2 } else { i.unique as u8 };
    idx.iter()
        .map(|a| {
            if a.name == "PRIMARY" {
                return None;
            }
            idx.iter()
                .find(|b| {
                    b.name != a.name
                        && b.kind == a.kind
                        && if a.columns == b.columns {
                            rank(a) < rank(b) || (rank(a) == rank(b) && a.name > b.name)
                        } else {
                            !a.unique && a.kind == "BTREE" && b.columns.starts_with(&a.columns)
                        }
                })
                .map(|b| b.name.clone())
        })
        .collect()
}

/// The statement the screen opens in the editor: ignore (IGNORED / INVISIBLE) or drop an index.
pub fn index_sql(schema: &str, table: &str, index: &str, action: &str, mariadb: bool) -> AppResult<String> {
    let t = format!("{}.{}", ident(schema), ident(table));
    match action {
        "ignore" => Ok(format!("ALTER TABLE {t} ALTER INDEX {} {};", ident(index), if mariadb { "IGNORED" } else { "INVISIBLE" })),
        "drop" => Ok(format!("ALTER TABLE {t} DROP INDEX {};", ident(index))),
        _ => Err(AppError::new("BAD_REQUEST", action)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ix(name: &str, unique: bool, kind: &str, cols: &[&str]) -> Index {
        Index {
            schema: "s".into(),
            table: "t".into(),
            name: name.into(),
            unique,
            kind: kind.into(),
            columns: cols.iter().map(|c| c.to_string()).collect(),
            ignored: false,
            fk: false,
            rows_read: None,
            covered_by: None,
        }
    }

    #[test]
    fn duplicate_and_redundant_indexes() {
        let t = [
            ix("PRIMARY", true, "BTREE", &["`id`"]),
            ix("by_id", false, "BTREE", &["`id`"]),            // same as PRIMARY
            ix("a", false, "BTREE", &["`a`"]),                 // prefix of a_b
            ix("a_b", false, "BTREE", &["`a`", "`b`"]),
            ix("a_b2", false, "BTREE", &["`a`", "`b`"]),       // exact duplicate of a_b, later name
            ix("u_a", true, "BTREE", &["`a`"]),                // UNIQUE: kept even if a prefix
            ix("b10", false, "BTREE", &["`b`(10)"]),           // prefix length: not compared with `b`
            ix("ft_a", false, "FULLTEXT", &["`a`"]),           // other kind
            ix("ft_ab", false, "FULLTEXT", &["`a`", "`b`"]),   // FULLTEXT prefixes are not redundant
        ];
        let got = covered_by(&t);
        let want = [None, Some("PRIMARY"), Some("a_b"), None, Some("a_b"), None, None, None, None];
        assert_eq!(got, want.map(|w| w.map(String::from)));
        // `a` is covered by `a_b` and by UNIQUE `u_a`: the first match in table order is enough.
    }

    #[test]
    fn index_statements() {
        assert_eq!(index_sql("s", "t`x", "i", "ignore", true).unwrap(), "ALTER TABLE `s`.`t``x` ALTER INDEX `i` IGNORED;");
        assert_eq!(index_sql("s", "t", "i", "ignore", false).unwrap(), "ALTER TABLE `s`.`t` ALTER INDEX `i` INVISIBLE;");
        assert_eq!(index_sql("s", "t", "i", "drop", true).unwrap(), "ALTER TABLE `s`.`t` DROP INDEX `i`;");
        assert_eq!(index_sql("s", "t", "i", "truncate", true).unwrap_err().code, "BAD_REQUEST");
    }

    /// OTARIA_TEST_DB="host:port:user:password" cargo test storage -- --ignored
    #[tokio::test]
    #[ignore]
    async fn sizes_and_health_on_test_server() {
        let spec = std::env::var("OTARIA_TEST_DB").expect("set OTARIA_TEST_DB");
        let p: Vec<&str> = spec.splitn(4, ':').collect();
        let pool = Pool::new(
            mysql_async::OptsBuilder::default().ip_or_hostname(p[0]).tcp_port(p[1].parse().unwrap()).user(Some(p[2])).pass(Some(p[3])).prefer_socket(false),
        );
        let mut conn = pool.get_conn().await.unwrap();
        conn.query_drop(
            "DROP DATABASE IF EXISTS otaria_health; CREATE DATABASE otaria_health; USE otaria_health;
             CREATE TABLE p (id INT PRIMARY KEY);
             CREATE TABLE c (id INT PRIMARY KEY, p_id INT, a INT, b INT, KEY fk_p (p_id), KEY a (a), KEY a_b (a, b), KEY used (b),
               FOREIGN KEY (p_id) REFERENCES p (id));
             INSERT INTO c VALUES (1, NULL, 1, 1), (2, NULL, 2, 2);
             SET GLOBAL userstat = ON; FLUSH INDEX_STATISTICS;",
        )
        .await
        .unwrap();
        // A connection opened after userstat is on: the batch above does not count its own reads.
        let mut reader = pool.get_conn().await.unwrap();
        reader.query_drop("SELECT * FROM otaria_health.c FORCE INDEX (used) WHERE b = 2").await.unwrap();
        drop(reader);

        let s = sizes(&pool, Some("otaria_health")).await.unwrap();
        assert_eq!(s.iter().map(|t| t.name.as_str()).collect::<std::collections::BTreeSet<_>>(), ["c", "p"].into());
        assert!(s.iter().all(|t| t.engine.as_deref() == Some("InnoDB") && t.data > 0));
        assert!(sizes(&pool, None).await.unwrap().iter().all(|t| t.schema != "mysql"), "system schemas left out");

        let h = health(&pool, Some("otaria_health"), true, "11.4.0").await.unwrap();
        assert_eq!(h.userstat, Some(true));
        let get = |n: &str| h.indexes.iter().find(|i| i.table == "c" && i.name == n).unwrap();
        assert_eq!(get("a").covered_by.as_deref(), Some("a_b"));
        assert!(get("fk_p").fk, "only index for the foreign key");
        assert!(get("used").rows_read.unwrap() > 0);
        assert_eq!(get("a_b").rows_read, Some(0));
        assert_eq!(get("PRIMARY").columns, ["`id`"]);

        conn.query_drop("SET GLOBAL userstat = OFF; DROP DATABASE otaria_health").await.unwrap();
    }
}
