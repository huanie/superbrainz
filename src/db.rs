use std::path::PathBuf;

use toasty::Db;
use tokio::sync::OnceCell;

use crate::features::{catalog::cache::CacheEntry, unix_now};

const CACHE_MAX_AGE_SECS: i64 = 604_800;

static DB: OnceCell<Db> = OnceCell::const_new();

fn database_path() -> anyhow::Result<PathBuf> {
    let dir = dirs::data_dir()
        .ok_or_else(|| anyhow::anyhow!("application data directory is unavailable"))?
        .join("com.superbrainz.app");
    std::fs::create_dir_all(&dir)?;
    Ok(dir.join("catalog.db"))
}

async fn init(db: &mut Db) -> anyhow::Result<()> {
    toasty::sql::query("PRAGMA journal_mode = WAL;")
        .exec(&mut *db)
        .await?;
    toasty::sql::query("PRAGMA busy_timeout = 5000;")
        .exec(&mut *db)
        .await?;
    toasty::embed_migrations!().apply(db).await?;
    let now_unix = unix_now();
    let cutoff = now_unix.saturating_sub(CACHE_MAX_AGE_SECS);
    let sql = format!("DELETE FROM cache_entries WHERE fetched_at < {cutoff};");
    toasty::sql::query(sql).exec(&mut *db).await?;
    Ok(())
}

pub async fn connect() -> anyhow::Result<Db> {
    let db = DB
        .get_or_try_init(|| async {
            let url = format!("sqlite:{}", database_path()?.display());
            let mut db = Db::builder()
                .models(toasty::models!(CacheEntry))
                .connect(&url)
                .await?;
            init(&mut db).await?;
            Ok::<_, anyhow::Error>(db)
        })
        .await?;
    Ok(db.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn init_configures_pragmas_and_applies_migrations_idempotently() {
        let mut db = Db::builder()
            .models(toasty::models!(CacheEntry))
            .connect("sqlite::memory:")
            .await
            .unwrap();
        init(&mut db).await.unwrap();
        let second = toasty::embed_migrations!().apply(&db).await.unwrap();
        assert_eq!(second.applied(), 0);
        assert_eq!(second.skipped(), 1);
    }

    #[tokio::test]
    async fn init_evicts_cache_entries_older_than_max_age() {
        let mut db = Db::builder()
            .models(toasty::models!(CacheEntry))
            .connect("sqlite::memory:")
            .await
            .unwrap();
        init(&mut db).await.unwrap();

        let now = unix_now();
        CacheEntry::upsert_by_key("stale-row")
            .payload("\"old\"".to_owned())
            .fetched_at(now - CACHE_MAX_AGE_SECS - 86_400)
            .exec(&mut db)
            .await
            .unwrap();
        CacheEntry::upsert_by_key("fresh-row")
            .payload("\"new\"".to_owned())
            .fetched_at(now - 60)
            .exec(&mut db)
            .await
            .unwrap();

        init(&mut db).await.unwrap();

        assert!(
            CacheEntry::get_by_key(&mut db, "stale-row")
                .await
                .unwrap_err()
                .is_record_not_found()
        );
        assert!(CacheEntry::get_by_key(&mut db, "fresh-row").await.is_ok());
    }
}
