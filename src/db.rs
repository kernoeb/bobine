use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use rusqlite::{Connection, ErrorCode, OptionalExtension, params};
use subtle::ConstantTimeEq;

const MAX_IDLE: usize = 4;

/// A small pool of SQLite connections. All calls block, so callers run them
/// through `Db::run`, which moves the work to tokio's blocking threads.
#[derive(Clone)]
pub struct Db {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for Db {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Db")
            .field("file", &self.inner.file)
            .finish_non_exhaustive()
    }
}

struct Inner {
    file: PathBuf,
    idle: Mutex<Vec<Connection>>,
    checkpoint_queued: AtomicBool,
}

pub struct Meta {
    pub size: i64,
    pub burn: bool,
    pub protected: bool,
    pub created_at: i64,
    pub expires_at: Option<i64>,
}

pub struct NewPaste<'a> {
    pub id: &'a str,
    pub data: &'a [u8],
    pub burn: bool,
    pub protected: bool,
    pub created_at: i64,
    /// Seconds the paste lives once confirmed; 0 means never.
    pub lifetime: i64,
    pub token_hash: &'a [u8],
    pub read_hash: &'a [u8],
}

pub enum Insert {
    Done,
    IdTaken,
    /// The paste would take the total size over the storage cap.
    Full,
}

const NOT_EXPIRED: &str = "(expires_at IS NULL OR expires_at > ?2)";

/// A pending paste that is never confirmed expires this long after creation.
pub const PENDING_SECS: i64 = 300;

impl Db {
    /// Opens or creates `dir/bobine.db` and brings its schema up to date.
    ///
    /// # Errors
    ///
    /// Fails when the folder or the database cannot be created or migrated.
    pub fn open(dir: &Path) -> rusqlite::Result<Db> {
        std::fs::create_dir_all(dir)
            .map_err(|e| rusqlite::Error::InvalidPath(format!("{}: {e}", dir.display()).into()))?;
        let file = dir.join("bobine.db");
        let conn = connect(&file)?;
        let dropped = migrate(&conn)?;
        if dropped > 0 {
            eprintln!("migration: deleted {dropped} pastes that have no read token");
        }
        Ok(Db {
            inner: Arc::new(Inner {
                file,
                idle: Mutex::new(vec![conn]),
                checkpoint_queued: AtomicBool::new(false),
            }),
        })
    }

    /// Runs `f` with a pooled connection on a blocking thread.
    ///
    /// # Errors
    ///
    /// Returns the error of `f`, or of opening a new connection.
    pub async fn run<T, F>(&self, f: F) -> rusqlite::Result<T>
    where
        T: Send + 'static,
        F: FnOnce(&Connection) -> rusqlite::Result<T> + Send + 'static,
    {
        let inner = self.inner.clone();
        tokio::task::spawn_blocking(move || {
            let conn = match inner
                .idle
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .pop()
            {
                Some(c) => c,
                None => connect(&inner.file)?,
            };
            let out = f(&conn);
            let mut idle = inner
                .idle
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if idle.len() < MAX_IDLE {
                idle.push(conn);
            }
            out
        })
        .await
        .unwrap_or_else(|e| Err(rusqlite::Error::ToSqlConversionFailure(Box::new(e))))
    }

    /// Moves the WAL into the main file and empties it in the background, so
    /// deleted bytes do not stay in the WAL. A burst of calls runs it once.
    pub fn checkpoint_soon(&self) {
        if self.inner.checkpoint_queued.swap(true, Ordering::AcqRel) {
            return;
        }
        let inner = self.inner.clone();
        let db = self.clone();
        tokio::spawn(async move {
            let res = db
                .run(move |c| {
                    // Clear first, so a delete during this checkpoint queues another.
                    inner.checkpoint_queued.store(false, Ordering::Release);
                    checkpoint(c)
                })
                .await;
            if let Err(e) = res {
                db.inner.checkpoint_queued.store(false, Ordering::Release);
                eprintln!("checkpoint failed: {e}");
            }
        });
    }
}

/// Copies the WAL into the main file and truncates the WAL to zero bytes.
pub fn checkpoint(conn: &Connection) -> rusqlite::Result<()> {
    conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
}

/// Creates the schema, or upgrades an older database.
/// Returns how many old pastes were deleted because they have no read hash.
fn migrate(conn: &Connection) -> rusqlite::Result<usize> {
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         BEGIN IMMEDIATE;
         CREATE TABLE IF NOT EXISTS pastes (
             id TEXT PRIMARY KEY NOT NULL,
             data BLOB NOT NULL,
             size INTEGER NOT NULL,
             burn INTEGER NOT NULL,
             created_at INTEGER NOT NULL,
             expires_at INTEGER,
             token_hash BLOB NOT NULL,
             read_hash BLOB,
             protected INTEGER NOT NULL DEFAULT 0,
             -- 1 until the creator confirms; meanwhile meta and read answer 404.
             pending INTEGER NOT NULL DEFAULT 0,
             -- The expiry to set on confirm, in seconds; 0 means never.
             lifetime INTEGER
         );
         CREATE INDEX IF NOT EXISTS pastes_expires_at ON pastes (expires_at)
             WHERE expires_at IS NOT NULL;
         -- One row with the total size of all pastes. The triggers keep it right
         -- whatever deletes a paste: burn read, delete, or cleanup.
         CREATE TABLE IF NOT EXISTS usage (
             id INTEGER PRIMARY KEY CHECK (id = 1),
             bytes INTEGER NOT NULL
         );
         CREATE TRIGGER IF NOT EXISTS pastes_usage_insert AFTER INSERT ON pastes BEGIN
             UPDATE usage SET bytes = bytes + NEW.size WHERE id = 1;
         END;
         CREATE TRIGGER IF NOT EXISTS pastes_usage_delete AFTER DELETE ON pastes BEGIN
             UPDATE usage SET bytes = bytes - OLD.size WHERE id = 1;
         END;",
    )?;
    let res = (|| {
        let has_column = |name: &str| -> rusqlite::Result<bool> {
            conn.query_row(
                "SELECT count(*) FROM pragma_table_info('pastes') WHERE name = ?1",
                [name],
                |r| r.get(0),
            )
        };
        if !has_column("read_hash")? {
            conn.execute("ALTER TABLE pastes ADD COLUMN read_hash BLOB", [])?;
        }
        if !has_column("protected")? {
            conn.execute(
                "ALTER TABLE pastes ADD COLUMN protected INTEGER NOT NULL DEFAULT 0",
                [],
            )?;
        }
        // Rows from before confirmation count as confirmed.
        if !has_column("pending")? {
            conn.execute(
                "ALTER TABLE pastes ADD COLUMN pending INTEGER NOT NULL DEFAULT 0",
                [],
            )?;
        }
        if !has_column("lifetime")? {
            conn.execute("ALTER TABLE pastes ADD COLUMN lifetime INTEGER", [])?;
        }
        // A paste without a read hash could be read with no token at all.
        let dropped = conn.execute("DELETE FROM pastes WHERE read_hash IS NULL", [])?;
        // Only a new usage table gets the first total; the triggers keep it after that.
        conn.execute(
            "INSERT OR IGNORE INTO usage (id, bytes) SELECT 1, COALESCE(SUM(size), 0) FROM pastes",
            [],
        )?;
        conn.execute_batch("PRAGMA user_version = 3; COMMIT;")?;
        Ok(dropped)
    })();
    if res.is_err() {
        let _ = conn.execute_batch("ROLLBACK");
    }
    res
}

fn connect(file: &Path) -> rusqlite::Result<Connection> {
    let conn = Connection::open(file)?;
    // secure_delete overwrites deleted pastes instead of leaving them in free pages.
    // temp_store: the scratch image has no /tmp for SQLite temp files.
    conn.execute_batch(
        "PRAGMA busy_timeout = 5000;
         PRAGMA synchronous = NORMAL;
         PRAGMA secure_delete = ON;
         PRAGMA temp_store = MEMORY;",
    )?;
    Ok(conn)
}

/// Inserts the paste as pending, unless it would take the total over
/// `max_storage` (`0` means no cap). The check and the insert are one statement.
pub fn insert(conn: &Connection, p: &NewPaste, max_storage: u64) -> rusqlite::Result<Insert> {
    let cap = if max_storage == 0 {
        i64::MAX
    } else {
        i64::try_from(max_storage).unwrap_or(i64::MAX)
    };
    let res = conn.execute(
        "INSERT INTO pastes
             (id, data, size, burn, created_at, expires_at, token_hash, read_hash, protected,
              pending, lifetime)
         SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 1, ?11
         WHERE (SELECT bytes FROM usage WHERE id = 1) <= ?10 - ?3",
        params![
            p.id,
            p.data,
            i64::try_from(p.data.len()).unwrap_or(i64::MAX),
            p.burn,
            p.created_at,
            p.created_at + PENDING_SECS,
            p.token_hash,
            p.read_hash,
            p.protected,
            cap,
            p.lifetime
        ],
    );
    match res {
        Ok(0) => Ok(Insert::Full),
        Ok(_) => Ok(Insert::Done),
        Err(rusqlite::Error::SqliteFailure(e, _)) if e.code == ErrorCode::ConstraintViolation => {
            Ok(Insert::IdTaken)
        }
        Err(e) => Err(e),
    }
}

fn read_hash_ok(stored: Option<Vec<u8>>, given: &[u8]) -> bool {
    stored.is_some_and(|h| bool::from(h.ct_eq(given)))
}

/// Returns the facts of a paste, or `None` if it is missing, expired or the
/// read hash does not match.
pub fn meta(
    conn: &Connection,
    id: &str,
    now: i64,
    read_hash: &[u8],
) -> rusqlite::Result<Option<Meta>> {
    let row = conn
        .query_row(
            &format!(
                "SELECT size, burn, created_at, expires_at, read_hash, protected FROM pastes
                 WHERE id = ?1 AND pending = 0 AND {NOT_EXPIRED}"
            ),
            params![id, now],
            |r| {
                let meta = Meta {
                    size: r.get(0)?,
                    burn: r.get(1)?,
                    created_at: r.get(2)?,
                    expires_at: r.get(3)?,
                    protected: r.get(5)?,
                };
                Ok((meta, r.get::<_, Option<Vec<u8>>>(4)?))
            },
        )
        .optional()?;
    Ok(row.and_then(|(meta, stored)| read_hash_ok(stored, read_hash).then_some(meta)))
}

/// Returns the bytes, and whether the read burned the paste, if the read hash
/// matches. The hash is first compared in constant time; a burn paste is then
/// removed by one DELETE that also checks the hash, so a wrong token never
/// deletes and two readers never both win.
pub fn read(
    conn: &Connection,
    id: &str,
    now: i64,
    read_hash: &[u8],
) -> rusqlite::Result<Option<(Vec<u8>, bool)>> {
    let row: Option<(bool, Option<Vec<u8>>)> = conn
        .query_row(
            &format!(
                "SELECT burn, read_hash FROM pastes WHERE id = ?1 AND pending = 0 AND {NOT_EXPIRED}"
            ),
            params![id, now],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((burn, stored)) = row else {
        return Ok(None);
    };
    if !read_hash_ok(stored, read_hash) {
        return Ok(None);
    }
    let sql = if burn {
        format!(
            "DELETE FROM pastes
             WHERE id = ?1 AND burn = 1 AND pending = 0 AND read_hash = ?3 AND {NOT_EXPIRED}
             RETURNING data"
        )
    } else {
        format!(
            "SELECT data FROM pastes
             WHERE id = ?1 AND pending = 0 AND read_hash = ?3 AND {NOT_EXPIRED}"
        )
    };
    let data: Option<Vec<u8>> = conn
        .query_row(&sql, params![id, now, read_hash], |r| r.get(0))
        .optional()?;
    Ok(data.map(|d| (d, burn)))
}

pub fn token_hash(conn: &Connection, id: &str, now: i64) -> rusqlite::Result<Option<Vec<u8>>> {
    conn.query_row(
        &format!("SELECT token_hash FROM pastes WHERE id = ?1 AND {NOT_EXPIRED}"),
        params![id, now],
        |r| r.get(0),
    )
    .optional()
}

/// Confirms a paste whose token the caller already checked: clears pending and
/// sets the chosen expiry from `now`, in one statement. Returns false if the
/// paste is gone. A paste confirmed before keeps its expiry.
pub fn confirm(conn: &Connection, id: &str, now: i64, token_hash: &[u8]) -> rusqlite::Result<bool> {
    let changed = conn.execute(
        &format!(
            "UPDATE pastes SET pending = 0,
                 expires_at = CASE WHEN lifetime = 0 THEN NULL ELSE ?2 + lifetime END
             WHERE id = ?1 AND pending = 1 AND token_hash = ?3 AND {NOT_EXPIRED}"
        ),
        params![id, now, token_hash],
    )?;
    if changed > 0 {
        return Ok(true);
    }
    let confirmed: Option<i64> = conn
        .query_row(
            &format!(
                "SELECT 1 FROM pastes
                 WHERE id = ?1 AND pending = 0 AND token_hash = ?3 AND {NOT_EXPIRED}"
            ),
            params![id, now, token_hash],
            |r| r.get(0),
        )
        .optional()?;
    Ok(confirmed.is_some())
}

pub fn delete(conn: &Connection, id: &str) -> rusqlite::Result<bool> {
    Ok(conn.execute("DELETE FROM pastes WHERE id = ?1", params![id])? > 0)
}

pub fn delete_expired(conn: &Connection, now: i64) -> rusqlite::Result<usize> {
    conn.execute(
        "DELETE FROM pastes WHERE expires_at IS NOT NULL AND expires_at <= ?1",
        params![now],
    )
}

/// Total bytes of all stored pastes, expired ones included until cleanup.
pub fn usage(conn: &Connection) -> rusqlite::Result<u64> {
    let n: i64 = conn.query_row("SELECT bytes FROM usage WHERE id = 1", [], |r| r.get(0))?;
    Ok(u64::try_from(n).unwrap_or(0))
}
