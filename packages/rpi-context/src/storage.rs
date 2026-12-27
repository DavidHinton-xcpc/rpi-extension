//! One bounded background writer per registration. The SQLite file and the
//! exported revision contain only the sanitized request summary.
use crate::context::snapshot;
use rusqlite::{params, Connection};
use serde_json::Value;
use std::{
    io::Write,
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
    time::Duration,
};

pub(crate) struct Record {
    pub session: String,
    pub time: i64,
    pub summary: Value,
    pub context: bool,
    pub history: bool,
    pub days: u32,
}

fn open(dir: &Path) -> rusqlite::Result<Connection> {
    let db = Connection::open_with_flags(
        dir.canonicalize()
            .map_err(|_| rusqlite::Error::InvalidPath(dir.to_owned()))?
            .join("stats.db"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE
            | rusqlite::OpenFlags::SQLITE_OPEN_CREATE
            | rusqlite::OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    db.busy_timeout(Duration::from_secs(2))?;
    db.execute_batch(
        "PRAGMA trusted_schema=OFF; PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL;",
    )?;
    let version: i32 = db.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    match version {
        0 => db.execute_batch(include_str!("schema.sql"))?,
        1 => (),
        _ => return Err(rusqlite::Error::InvalidQuery),
    }
    Ok(db)
}

fn insert(db: &mut Connection, r: &Record) -> rusqlite::Result<i64> {
    let transaction = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let before = r.time.saturating_sub(i64::from(r.days) * 86_400_000);
    transaction.execute("DELETE FROM panel_events WHERE at_ms < ?1", [before])?;
    transaction.execute(
        "INSERT INTO panel_events(at_ms,session_id,model,body) VALUES(?1,?2,?3,?4)",
        params![
            r.time,
            r.session,
            r.summary["model"].as_str(),
            r.summary.to_string()
        ],
    )?;
    let revision = transaction.last_insert_rowid();
    transaction.commit()?;
    Ok(revision)
}

fn store(
    root: &Path,
    db: &mut Option<Connection>,
    record: Record,
) -> Result<(), Box<dyn std::error::Error>> {
    let dir = snapshot::directory(root, true)?;
    if record.context && snapshot::publish_at(root, &record.session, &record.summary).is_err() {
        eprintln!("[rpi-context] snapshot write failed");
    }
    if record.history {
        if db.is_none() {
            *db = Some(open(&dir)?);
        }
        insert(db.as_mut().expect("database opened"), &record)?;
    }
    let mut file = tempfile::NamedTempFile::new_in(&dir)?;
    write!(file, "{}", record.time)?;
    file.persist(dir.join("revision"))?;
    Ok(())
}

pub(crate) struct Writer {
    tx: Option<mpsc::SyncSender<Record>>,
    thread: Option<thread::JoinHandle<()>>,
}
impl Writer {
    pub fn start(root: PathBuf) -> std::io::Result<Self> {
        let (tx, rx) = mpsc::sync_channel(128);
        let thread = thread::Builder::new()
            .name("rpi-stats-writer".into())
            .spawn(move || {
                let mut db = None;
                for record in rx {
                    if store(&root, &mut db, record).is_err() {
                        db = None;
                        eprintln!("[rpi-context] local statistics write failed");
                    }
                }
            })?;
        Ok(Self {
            tx: Some(tx),
            thread: Some(thread),
        })
    }
    pub fn send(&self, record: Record) {
        if self
            .tx
            .as_ref()
            .is_none_or(|tx| tx.try_send(record).is_err())
        {
            eprintln!("[rpi-context] writer unavailable or queue full, dropped one sample");
        }
    }
}
impl Drop for Writer {
    fn drop(&mut self) {
        self.tx.take();
        if let Some(worker) = self.thread.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn record(day: i64) -> Record {
        Record {
            session: "test".into(),
            time: day * 86_400_000,
            summary: json!({"model":"demo","output":2}),
            context: false,
            history: true,
            days: 3,
        }
    }
    #[test]
    fn wal_retention_and_time_index() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = open(dir.path()).unwrap();
        assert_eq!(
            db.query_row("PRAGMA journal_mode", [], |r| r.get::<_, String>(0))
                .unwrap(),
            "wal"
        );
        for d in [1, 3, 6, 6] {
            insert(&mut db, &record(d)).unwrap();
        }
        let count: i64 = db
            .query_row("SELECT count(*) FROM panel_events", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 3);
        let plan:String=db.query_row("EXPLAIN QUERY PLAN SELECT body FROM panel_events WHERE at_ms>=?1 AND at_ms<?2 ORDER BY at_ms, seq",[0,1],|r| r.get(3)).unwrap();
        assert!(plan.contains("panel_events_time"), "{plan}");
    }
    #[test]
    fn drains_before_close_and_respects_opt_in() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let cfg = crate::config::Config::load(root);
        assert!(!cfg.context && !cfg.history);
        let dir = snapshot::directory(root, true).unwrap();
        std::fs::write(
            dir.join("collection.json"),
            br#"{"history":true,"context":false}"#,
        )
        .unwrap();
        let cfg = crate::config::Config::load(root);
        assert!(cfg.history && !cfg.context);
        let writer = Writer::start(root.to_owned()).unwrap();
        writer.send(record(2));
        drop(writer);
        let db = open(&dir).unwrap();
        let count: i64 = db
            .query_row("SELECT count(*) FROM panel_events", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 1);
        assert!(dir.join("revision").exists());
    }
}
