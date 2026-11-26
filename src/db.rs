use std::path::PathBuf;

use toasty::Db;
use tokio::sync::OnceCell;

use crate::features::catalog::cache::CacheEntry;

static DB: OnceCell<Db> = OnceCell::const_new();

fn database_path() -> anyhow::Result<PathBuf> {
    let dir = dirs::data_dir()
        .ok_or_else(|| anyhow::anyhow!("application data directory is unavailable"))?
        .join("com.superbrainz.app");
    std::fs::create_dir_all(&dir)?;
    Ok(dir.join("catalog.db"))
}

pub async fn connect() -> anyhow::Result<Db> {
    let db = DB
        .get_or_try_init(|| async {
            let url = format!("sqlite:{}", database_path()?.display());
            let mut db = Db::builder()
                .models(toasty::models!(CacheEntry))
                .connect(&url)
                .await?;
            toasty::sql::statement(
                "CREATE TABLE IF NOT EXISTS cache_entries (
                    \"key\" TEXT NOT NULL,
                    \"payload\" TEXT NOT NULL,
                    \"fetched_at\" BIGINT NOT NULL,
                    PRIMARY KEY (\"key\")
                )",
            )
            .exec(&mut db)
            .await?;
            Ok::<_, anyhow::Error>(db)
        })
        .await?;
    Ok(db.clone())
}
