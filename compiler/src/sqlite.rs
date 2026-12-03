use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex, Weak};

static DATABASE_LOCKS: LazyLock<Mutex<HashMap<PathBuf, Weak<Mutex<()>>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Return a process-wide write lock shared by connections to the same file.
pub fn database_lock(path: &str) -> Arc<Mutex<()>> {
    if path == ":memory:" {
        return Arc::new(Mutex::new(()));
    }

    let key = std::fs::canonicalize(path).unwrap_or_else(|_| PathBuf::from(path));
    let mut locks = DATABASE_LOCKS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    locks.retain(|_, lock| lock.strong_count() > 0);

    if let Some(lock) = locks.get(&key).and_then(Weak::upgrade) {
        return lock;
    }

    let lock = Arc::new(Mutex::new(()));
    locks.insert(key, Arc::downgrade(&lock));
    lock
}

/// Set up WAL once per database file and return its shared write lock.
pub fn configure_connection(
    connection: &rusqlite::Connection,
    path: &str,
) -> rusqlite::Result<Arc<Mutex<()>>> {
    let lock = database_lock(path);
    if path != ":memory:" {
        let _guard = lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mode: String = connection.query_row("PRAGMA journal_mode", [], |row| row.get(0))?;
        if !mode.eq_ignore_ascii_case("wal") {
            let _: String =
                connection.query_row("PRAGMA journal_mode=WAL", [], |row| row.get(0))?;
        }
    }
    Ok(lock)
}
