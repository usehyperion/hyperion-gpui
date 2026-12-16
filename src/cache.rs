use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::Result;
use gpui_kit::Global;
use rusqlite::{Connection, ErrorCode, OptionalExtension, params};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

const ZSTD_LEVEL: i32 = 3;

/// How long an entry is kept if it isn't written again.
pub const TTL: Duration = Duration::from_hours(720);

/// How long fetched data is used before [`Cache::revalidate`] refetches it.
const FRESH: Duration = Duration::from_hours(1);

/// A key-value store on disk for API responses and images, so they're
/// available at once on the next launch.
#[derive(Clone)]
pub struct Cache(Arc<Mutex<Connection>>);

impl Global for Cache {}

#[derive(Serialize, Deserialize)]
struct Entry<T> {
    data: T,
    fetched_at: i64,
}

impl Cache {
    /// Opens the cache at `path`, recreating it if it's corrupt, or falls back
    /// to one in memory.
    pub fn open(path: &Path) -> Self {
        match Self::init(Connection::open(path)) {
            Ok(cache) => return cache,
            Err(error) if is_corrupt(&error) => {
                tracing::warn!(%error, "Cache is corrupt, recreating it");
            }
            Err(error) => {
                tracing::error!(%error, "Failed to open cache, falling back to memory");
                return Self::in_memory();
            }
        }

        for suffix in ["", "-wal", "-shm"] {
            let mut file = path.as_os_str().to_owned();
            file.push(suffix);

            let _ = fs::remove_file(file);
        }

        match Self::init(Connection::open(path)) {
            Ok(cache) => cache,
            Err(error) => {
                tracing::error!(%error, "Failed to recreate cache, falling back to memory");
                Self::in_memory()
            }
        }
    }

    pub fn in_memory() -> Self {
        Self::init(Connection::open_in_memory()).expect("Failed to open in-memory cache")
    }

    fn init(conn: rusqlite::Result<Connection>) -> rusqlite::Result<Self> {
        let conn = conn?;

        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;

            CREATE TABLE IF NOT EXISTS cache (
                key TEXT PRIMARY KEY,
                value BLOB NOT NULL,
                expires_at INTEGER
            );",
        )?;

        // Expired rows are filtered out on read, so purging once per launch is
        // enough to keep the file from growing.
        conn.execute("DELETE FROM cache WHERE expires_at <= ?1", [now()])?;

        Ok(Self(Arc::new(Mutex::new(conn))))
    }

    /// Resolves `None` if the entry is missing, expired, or can't be read.
    pub async fn get(&self, key: String) -> Option<Vec<u8>> {
        let conn = self.0.clone();

        let result = smol::unblock(move || {
            conn.lock()
                .unwrap()
                .query_row(
                    "SELECT value FROM cache WHERE key = ?1 AND (expires_at IS NULL OR expires_at > ?2)",
                    params![key, now()],
                    |row| row.get(0),
                )
                .optional()
        })
        .await;

        result.unwrap_or_else(|error| {
            tracing::warn!(%error, "Failed to read from the cache");
            None
        })
    }

    /// Failing to write only means the value is fetched again next time, so
    /// it's logged rather than returned.
    pub async fn set(&self, key: String, value: Vec<u8>, ttl: Duration) {
        let conn = self.0.clone();
        let expires_at = now() + ttl.as_secs() as i64;

        let result = smol::unblock(move || {
            conn.lock().unwrap().execute(
                "INSERT OR REPLACE INTO cache (key, value, expires_at) VALUES (?1, ?2, ?3)",
                params![key, value, expires_at],
            )
        })
        .await;

        if let Err(error) = result {
            tracing::warn!(%error, "Failed to write to the cache");
        }
    }

    pub async fn remove(&self, key: String) {
        let conn = self.0.clone();

        let result = smol::unblock(move || {
            conn.lock()
                .unwrap()
                .execute("DELETE FROM cache WHERE key = ?1", [key])
        })
        .await;

        if let Err(error) = result {
            tracing::warn!(%error, "Failed to remove from the cache");
        }
    }

    /// Passes the cached data to `apply` at once. If there is none or it's
    /// older than an hour, fetches it again, caches it, and passes that too.
    pub async fn revalidate<T, F>(
        &self,
        key: &str,
        fetch: impl FnOnce() -> F,
        mut apply: impl FnMut(T),
    ) -> Result<()>
    where
        T: Serialize + DeserializeOwned,
        F: Future<Output = Result<T>>,
    {
        let entry = self.get_json::<Entry<T>>(key).await;
        let fresh = entry
            .as_ref()
            .is_some_and(|entry| now() - entry.fetched_at < FRESH.as_secs() as i64);

        if let Some(entry) = entry {
            apply(entry.data);
        }

        if fresh {
            return Ok(());
        }

        let entry = Entry {
            data: fetch().await?,
            fetched_at: now(),
        };

        self.set_json(key, &entry).await;
        apply(entry.data);

        Ok(())
    }

    async fn get_json<T: DeserializeOwned>(&self, key: &str) -> Option<T> {
        let blob = self.get(key.to_owned()).await?;

        let value = zstd::decode_all(blob.as_slice())
            .map_err(anyhow::Error::from)
            .and_then(|json| Ok(serde_json::from_slice(&json)?));

        value
            .inspect_err(|error| tracing::warn!("Failed to read {key} from the cache: {error:#}"))
            .ok()
    }

    async fn set_json<T: Serialize>(&self, key: &str, value: &T) {
        let blob = serde_json::to_vec(value)
            .map_err(anyhow::Error::from)
            .and_then(|json| Ok(zstd::encode_all(json.as_slice(), ZSTD_LEVEL)?));

        match blob {
            Ok(blob) => self.set(key.to_owned(), blob, TTL).await,
            Err(error) => tracing::warn!("Failed to write {key} to the cache: {error:#}"),
        }
    }
}

fn is_corrupt(error: &rusqlite::Error) -> bool {
    matches!(
        error.sqlite_error_code(),
        Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase)
    )
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use anyhow::Result;

    use super::{Cache, Entry, FRESH, now};

    /// Runs `revalidate` and returns everything it applied, in order.
    fn revalidate(cache: &Cache, fetched: Result<&str>) -> (Result<()>, Vec<String>) {
        let mut applied = Vec::new();
        let fetched = fetched.map(str::to_owned);

        let result = smol::block_on(cache.revalidate(
            "key",
            || async { fetched },
            |data: String| applied.push(data),
        ));

        (result, applied)
    }

    fn store(cache: &Cache, data: &str, age: Duration) {
        let entry = Entry {
            data: data.to_owned(),
            fetched_at: now() - age.as_secs() as i64,
        };

        smol::block_on(cache.set_json("key", &entry));
    }

    #[test]
    fn fetches_and_stores_on_a_miss() {
        let cache = Cache::in_memory();

        assert_eq!(revalidate(&cache, Ok("new")).1, ["new"]);
        // Stored, so a failing fetch now goes unnoticed
        assert_eq!(
            revalidate(&cache, Err(anyhow::anyhow!("offline"))).1,
            ["new"]
        );
    }

    #[test]
    fn uses_fresh_data_without_fetching() {
        let cache = Cache::in_memory();
        store(&cache, "cached", Duration::ZERO);

        let (result, applied) = revalidate(&cache, Err(anyhow::anyhow!("fetched")));

        assert!(result.is_ok());
        assert_eq!(applied, ["cached"]);
    }

    #[test]
    fn shows_stale_data_then_replaces_it() {
        let cache = Cache::in_memory();
        store(&cache, "stale", FRESH + Duration::from_secs(1));

        assert_eq!(revalidate(&cache, Ok("new")).1, ["stale", "new"]);
        assert_eq!(revalidate(&cache, Ok("newer")).1, ["new"]);
    }

    #[test]
    fn keeps_stale_data_when_the_fetch_fails() {
        let cache = Cache::in_memory();
        store(&cache, "stale", FRESH + Duration::from_secs(1));

        let (result, applied) = revalidate(&cache, Err(anyhow::anyhow!("offline")));

        assert!(result.is_err());
        assert_eq!(applied, ["stale"]);
    }

    #[test]
    fn misses_expired_entries() {
        let cache = Cache::in_memory();

        smol::block_on(async {
            cache
                .set("live".into(), b"a".to_vec(), Duration::from_mins(1))
                .await;
            cache
                .set("expired".into(), b"b".to_vec(), Duration::ZERO)
                .await;

            assert_eq!(cache.get("live".into()).await.as_deref(), Some(&b"a"[..]));
            assert_eq!(cache.get("expired".into()).await, None);
        });
    }

    #[test]
    fn misses_entries_it_cant_decode() {
        let cache = Cache::in_memory();
        smol::block_on(cache.set("key".into(), b"not zstd".to_vec(), Duration::from_mins(1)));

        let (result, applied) = revalidate(&cache, Ok("new"));

        assert!(result.is_ok());
        assert_eq!(applied, ["new"]);
    }
}
