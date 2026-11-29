//! Diagnostics: the slow query log (when written to the `mysql.slow_log` table), the latest InnoDB
//! deadlock (parsed from SHOW ENGINE INNODB STATUS) and scheduled events with the scheduler state.
//! Read-only: switches open their statement in the editor.

use mysql_async::prelude::Queryable;
use mysql_async::{Pool, Row};
use serde::Serialize;

use crate::browse::ident;
use crate::error::{AppError, AppResult};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SlowQuery {
    pub start: String,
    pub user_host: String,
    /// Seconds.
    pub query_time: f64,
    pub lock_time: f64,
    pub rows_sent: u64,
    pub rows_examined: u64,
    pub db: String,
    pub sql: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SlowLog {
    pub enabled: bool,
    /// log_output: FILE, TABLE, NONE or a mix.
    pub output: String,
    pub long_query_time: f64,
    /// Read only when log_output includes TABLE; slowest first.
    pub queries: Vec<SlowQuery>,
    /// Turns the log on into the table, keeping the current outputs.
    pub turn_on_sql: String,
}

pub async fn slow_log(pool: &Pool) -> AppResult<SlowLog> {
    let mut conn = pool.get_conn().await?;
    let (enabled, output, long_query_time): (bool, String, f64) = conn
        .query_first("SELECT @@global.slow_query_log, @@global.log_output, @@global.long_query_time + 0e0")
        .await?
        .unwrap_or((false, String::new(), 10.0));
    let mut queries = Vec::new();
    if output.to_uppercase().contains("TABLE") {
        // ponytail: the 500 slowest rows; grouping similar statements can come when asked.
        let rows: Vec<Row> = conn
            .query(
                "SELECT CAST(start_time AS CHAR), user_host, TIME_TO_SEC(query_time) + 0e0, TIME_TO_SEC(lock_time) + 0e0, rows_sent,
                        rows_examined, db, CONVERT(sql_text USING utf8mb4)
                   FROM mysql.slow_log ORDER BY query_time DESC LIMIT 500",
            )
            .await?;
        queries = rows
            .into_iter()
            .map(|mut r| SlowQuery {
                start: r.take(0).unwrap_or_default(),
                user_host: r.take(1).unwrap_or_default(),
                query_time: r.take(2).unwrap_or_default(),
                lock_time: r.take(3).unwrap_or_default(),
                rows_sent: r.take(4).unwrap_or_default(),
                rows_examined: r.take(5).unwrap_or_default(),
                db: r.take(6).unwrap_or_default(),
                sql: r.take(7).unwrap_or_default(),
            })
            .collect();
    }
    let turn_on_sql = slow_on_sql(&output);
    Ok(SlowLog { enabled, output, long_query_time, queries, turn_on_sql })
}

/// Adds TABLE to log_output (NONE is replaced), turns the log on, logs statements over 1 s.
fn slow_on_sql(output: &str) -> String {
    let up = output.to_uppercase();
    let out = if up.contains("TABLE") {
        up
    } else if up.is_empty() || up == "NONE" {
        "TABLE".into()
    } else {
        format!("{up},TABLE")
    };
    format!("SET GLOBAL log_output = '{}';\nSET GLOBAL slow_query_log = ON;\nSET GLOBAL long_query_time = 1;\n", out.replace('\'', "''"))
}

#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DeadlockTrx {
    /// 1 or 2, as InnoDB numbers them.
    pub number: u32,
    pub thread_id: Option<u64>,
    pub query: String,
    /// "index PRIMARY of table `db`.`t`, lock_mode X locks rec but not gap waiting"
    pub waiting_for: Option<String>,
    /// A lock this transaction holds (HOLDS THE LOCK(S), MySQL).
    pub holds: Option<String>,
    /// The other transaction's lock in the way (CONFLICTING WITH, MariaDB).
    pub blocked_by: Option<String>,
}

#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Deadlock {
    pub when: String,
    pub transactions: Vec<DeadlockTrx>,
    pub rolled_back: Option<u32>,
    /// The whole section, for the details.
    pub raw: String,
}

/// The latest deadlock since the server started, None if there was none. Needs PROCESS.
pub async fn deadlock(pool: &Pool) -> AppResult<Option<Deadlock>> {
    let row: Option<(String, String, String)> = pool.get_conn().await?.query_first("SHOW ENGINE INNODB STATUS").await?;
    Ok(row.and_then(|(_, _, status)| parse_deadlock(&status)))
}

/// "LATEST DETECTED DEADLOCK" section of SHOW ENGINE INNODB STATUS.
fn parse_deadlock(status: &str) -> Option<Deadlock> {
    let lines: Vec<&str> = status.lines().collect();
    let start = lines.iter().position(|l| l.trim() == "LATEST DETECTED DEADLOCK")?;
    // Ends at the next section title, which follows a line of dashes.
    let end = (start + 2..lines.len()).find(|&i| lines[i].starts_with("---") && lines.get(i + 1).is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_uppercase() || c == ' '))).unwrap_or(lines.len());
    let body = &lines[start + 2..end];
    let when = body.first().map(|l| l.split_whitespace().take(2).collect::<Vec<_>>().join(" ")).unwrap_or_default();

    let mut transactions: Vec<DeadlockTrx> = Vec::new();
    let mut rolled_back = None;
    // What the next lock line answers: 'w' waiting for, 'h' holds, 'c' blocked by.
    let mut expect: Option<char> = None;
    let mut in_query = false;
    for l in body.iter().skip(1) {
        if let Some(n) = l.strip_prefix("*** (").and_then(|r| r.strip_suffix(") TRANSACTION:")).and_then(|n| n.parse().ok()) {
            transactions.push(DeadlockTrx { number: n, thread_id: None, query: String::new(), waiting_for: None, holds: None, blocked_by: None });
            (in_query, expect) = (false, None);
            continue;
        }
        if let Some(n) = l.strip_prefix("*** WE ROLL BACK TRANSACTION (").and_then(|r| r.strip_suffix(')')) {
            rolled_back = n.parse().ok();
            continue;
        }
        if l.starts_with("***") {
            in_query = false;
            expect = if l.contains("WAITING FOR") {
                Some('w')
            } else if l.contains("HOLDS") {
                Some('h')
            } else if l.contains("CONFLICTING") {
                Some('c')
            } else {
                None
            };
            continue;
        }
        let Some(t) = transactions.last_mut() else { continue };
        if let Some(i) = l.find(" thread id ") {
            t.thread_id = l[i + 11..].split(|c: char| !c.is_ascii_digit()).next().and_then(|n| n.parse().ok());
            in_query = true;
        } else if in_query {
            if !t.query.is_empty() {
                t.query.push('\n');
            }
            t.query.push_str(l);
        } else if let Some(k) = expect.filter(|_| l.starts_with("RECORD LOCKS") || l.starts_with("TABLE LOCK")) {
            let lock = Some(lock_summary(l));
            match k {
                'w' => t.waiting_for = lock,
                'h' => t.holds = lock,
                _ => t.blocked_by = lock,
            }
            expect = None;
        }
    }
    Some(Deadlock { when, transactions, rolled_back, raw: body.join("\n").trim().to_string() })
}

/// "RECORD LOCKS space id 9 page no 3 n bits 320 index PRIMARY of table `d`.`a` trx id 14108 lock_mode X waiting"
/// → "index PRIMARY of table `d`.`a`, lock_mode X waiting"
fn lock_summary(l: &str) -> String {
    let from = l.find("index ").or_else(|| l.find("table ")).unwrap_or(0);
    match l[from..].find(" trx id ") {
        Some(i) => {
            let what = &l[from..from + i];
            let after = l[from + i + 8..].trim_start_matches(|c: char| c.is_ascii_digit()).trim();
            if after.is_empty() { what.to_string() } else { format!("{what}, {after}") }
        }
        None => l[from..].to_string(),
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Event {
    pub schema: String,
    pub name: String,
    /// ENABLED | DISABLED | SLAVESIDE_DISABLED
    pub status: String,
    /// One-time events.
    pub execute_at: Option<String>,
    /// Recurring events: "1 DAY", "1:30 HOUR_MINUTE".
    pub every: Option<String>,
    pub starts: Option<String>,
    pub ends: Option<String>,
    pub last_executed: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Events {
    /// ON | OFF | DISABLED (DISABLED: set at startup, cannot change while running).
    pub scheduler: String,
    pub events: Vec<Event>,
}

pub async fn events(pool: &Pool) -> AppResult<Events> {
    let mut conn = pool.get_conn().await?;
    let scheduler: String = conn.query_first("SELECT @@global.event_scheduler").await?.unwrap_or_default();
    let rows: Vec<Row> = conn
        .query(
            "SELECT EVENT_SCHEMA, EVENT_NAME, STATUS, CAST(EXECUTE_AT AS CHAR), IF(INTERVAL_VALUE IS NULL, NULL, CONCAT(INTERVAL_VALUE, ' ', INTERVAL_FIELD)),
                    CAST(STARTS AS CHAR), CAST(ENDS AS CHAR), CAST(LAST_EXECUTED AS CHAR)
               FROM information_schema.EVENTS ORDER BY EVENT_SCHEMA, EVENT_NAME",
        )
        .await?;
    let events = rows
        .into_iter()
        .map(|mut r| Event {
            schema: r.take(0).unwrap_or_default(),
            name: r.take(1).unwrap_or_default(),
            status: r.take(2).unwrap_or_default(),
            execute_at: r.take(3).unwrap_or_default(),
            every: r.take(4).unwrap_or_default(),
            starts: r.take(5).unwrap_or_default(),
            ends: r.take(6).unwrap_or_default(),
            last_executed: r.take(7).unwrap_or_default(),
        })
        .collect();
    Ok(Events { scheduler: scheduler.to_uppercase(), events })
}

/// ENABLE / DISABLE one event, or turn the scheduler on (`schema` and `name` empty), for the editor.
pub fn event_sql(schema: &str, name: &str, action: &str) -> AppResult<String> {
    match action {
        "enable" => Ok(format!("ALTER EVENT {}.{} ENABLE;", ident(schema), ident(name))),
        "disable" => Ok(format!("ALTER EVENT {}.{} DISABLE;", ident(schema), ident(name))),
        "scheduler" => Ok("SET GLOBAL event_scheduler = ON;".into()),
        _ => Err(AppError::new("BAD_REQUEST", action)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Captured from MariaDB 12.3 after a two-row deadlock (record dumps shortened).
    const MARIADB: &str = "=====================================
2026-11-29 18:25:23 INNODB MONITOR OUTPUT
------------------------
LATEST DETECTED DEADLOCK
------------------------
2026-11-29 18:25:21 0xffff8d38afe0
*** (1) TRANSACTION:
TRANSACTION 14108, ACTIVE 1 sec starting index read
mysql tables in use 1, locked 1
LOCK WAIT 3 lock struct(s), heap size 1120, 2 row lock(s), undo log entries 1
MariaDB thread id 2008, OS thread handle 281473051045856, query id 22885 192.168.107.1 root Updating
UPDATE dl.a SET v=2 WHERE id=1
*** WAITING FOR THIS LOCK TO BE GRANTED:
RECORD LOCKS space id 1641 page no 3 n bits 320 index PRIMARY of table `dl`.`a` trx id 14108 lock_mode X locks rec but not gap waiting
Record lock, heap no 2 PHYSICAL RECORD: n_fields 4; compact format; info bits 0
 0: len 4; hex 80000001; asc     ;;

*** CONFLICTING WITH:
RECORD LOCKS space id 1641 page no 3 n bits 320 index PRIMARY of table `dl`.`a` trx id 14107 lock_mode X locks rec but not gap
Record lock, heap no 2 PHYSICAL RECORD: n_fields 4; compact format; info bits 0

*** (2) TRANSACTION:
TRANSACTION 14107, ACTIVE 1 sec starting index read
MariaDB thread id 2007, OS thread handle 281473032663008, query id 22884 192.168.107.1 root Updating
UPDATE dl.a SET v=1
WHERE id=2
*** WAITING FOR THIS LOCK TO BE GRANTED:
RECORD LOCKS space id 1641 page no 3 n bits 320 index PRIMARY of table `dl`.`a` trx id 14107 lock_mode X locks rec but not gap waiting

*** CONFLICTING WITH:
RECORD LOCKS space id 1641 page no 3 n bits 320 index PRIMARY of table `dl`.`a` trx id 14108 lock_mode X locks rec but not gap

*** WE ROLL BACK TRANSACTION (1)
------------
TRANSACTIONS
------------
Trx id counter 14113
";

    #[test]
    fn parses_the_latest_deadlock() {
        let d = parse_deadlock(MARIADB).unwrap();
        assert_eq!(d.when, "2026-11-29 18:25:21");
        assert_eq!(d.rolled_back, Some(1));
        assert_eq!(d.transactions.len(), 2);
        let (a, b) = (&d.transactions[0], &d.transactions[1]);
        assert_eq!((a.number, a.thread_id, a.query.as_str()), (1, Some(2008), "UPDATE dl.a SET v=2 WHERE id=1"));
        assert_eq!(a.waiting_for.as_deref(), Some("index PRIMARY of table `dl`.`a`, lock_mode X locks rec but not gap waiting"));
        assert_eq!(a.blocked_by.as_deref(), Some("index PRIMARY of table `dl`.`a`, lock_mode X locks rec but not gap"));
        assert_eq!(a.holds, None);
        assert_eq!(b.query, "UPDATE dl.a SET v=1\nWHERE id=2", "multi-line statement kept");
        assert!(d.raw.starts_with("2026-11-29 18:25:21") && d.raw.ends_with("*** WE ROLL BACK TRANSACTION (1)"));
        assert!(!d.raw.contains("Trx id counter"), "stops at the next section");
        assert_eq!(parse_deadlock("=====\nTRANSACTIONS\n------------\n"), None);
    }

    #[test]
    fn mysql_holds_and_table_locks() {
        let s = "LATEST DETECTED DEADLOCK\n------------------------\n2026-01-02 03:04:05 140\n*** (1) TRANSACTION:\nMySQL thread id 12, OS thread handle 1, query id 9 localhost root updating\nDELETE FROM t\n*** (1) HOLDS THE LOCK(S):\nTABLE LOCK table `d`.`t` trx id 77 lock mode IX\n*** WE ROLL BACK TRANSACTION (2)\n";
        let d = parse_deadlock(s).unwrap();
        assert_eq!(d.transactions[0].thread_id, Some(12));
        assert_eq!(d.transactions[0].holds.as_deref(), Some("table `d`.`t`, lock mode IX"));
        assert_eq!(d.rolled_back, Some(2));
    }

    #[test]
    fn statements() {
        assert_eq!(slow_on_sql("FILE"), "SET GLOBAL log_output = 'FILE,TABLE';\nSET GLOBAL slow_query_log = ON;\nSET GLOBAL long_query_time = 1;\n");
        assert!(slow_on_sql("NONE").starts_with("SET GLOBAL log_output = 'TABLE';"));
        assert!(slow_on_sql("table,file").starts_with("SET GLOBAL log_output = 'TABLE,FILE';"));
        assert_eq!(event_sql("s", "e`v", "disable").unwrap(), "ALTER EVENT `s`.`e``v` DISABLE;");
        assert_eq!(event_sql("", "", "scheduler").unwrap(), "SET GLOBAL event_scheduler = ON;");
        assert_eq!(event_sql("s", "e", "drop").unwrap_err().code, "BAD_REQUEST");
    }

    /// OTARIA_TEST_DB="host:port:user:password" cargo test diagnostics -- --ignored
    #[tokio::test]
    #[ignore]
    async fn on_test_server() {
        let spec = std::env::var("OTARIA_TEST_DB").expect("set OTARIA_TEST_DB");
        let p: Vec<&str> = spec.splitn(4, ':').collect();
        let pool = Pool::new(
            mysql_async::OptsBuilder::default().ip_or_hostname(p[0]).tcp_port(p[1].parse().unwrap()).user(Some(p[2])).pass(Some(p[3])).prefer_socket(false),
        );
        let mut conn = pool.get_conn().await.unwrap();
        let (out, on): (String, bool) = conn.query_first("SELECT @@global.log_output, @@global.slow_query_log").await.unwrap().unwrap();
        conn.query_drop(
            "SET GLOBAL log_output = 'TABLE'; SET GLOBAL slow_query_log = ON; SET GLOBAL long_query_time = 0;
             DROP DATABASE IF EXISTS otaria_diag; CREATE DATABASE otaria_diag;
             CREATE EVENT otaria_diag.nightly ON SCHEDULE EVERY 1 DAY DISABLE DO SELECT 1;",
        )
        .await
        .unwrap();
        // long_query_time applies to connections opened afterwards.
        let mut slow = pool.get_conn().await.unwrap();
        slow.query_drop("SELECT SLEEP(0.2), 'otaria-slow-marker'").await.unwrap();
        drop(slow);

        let log = slow_log(&pool).await.unwrap();
        assert!(log.enabled && log.output.contains("TABLE"));
        let q = log.queries.iter().find(|q| q.sql.contains("otaria-slow-marker")).expect("logged");
        assert!(q.query_time >= 0.2);

        let ev = events(&pool).await.unwrap();
        let e = ev.events.iter().find(|e| e.schema == "otaria_diag").unwrap();
        assert_eq!((e.name.as_str(), e.status.as_str(), e.every.as_deref()), ("nightly", "DISABLED", Some("1 DAY")));
        assert!(["ON", "OFF", "DISABLED"].contains(&ev.scheduler.as_str()));

        deadlock(&pool).await.unwrap(); // reads and parses whatever the server has

        conn.query_drop(format!(
            "SET GLOBAL long_query_time = 10; SET GLOBAL slow_query_log = {}; SET GLOBAL log_output = '{out}'; TRUNCATE mysql.slow_log; DROP DATABASE otaria_diag",
            on as u8
        ))
        .await
        .unwrap();
    }
}
