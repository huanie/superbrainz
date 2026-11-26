use std::{
    future::Future,
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Serialize, de::DeserializeOwned};
use toasty::Db;

use super::provider::ProviderError;

#[derive(Debug, toasty::Model)]
pub struct CacheEntry {
    #[key]
    pub key: String,
    pub payload: String,
    pub fetched_at: i64,
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs() as i64)
}

async fn load_entry(db: &mut Db, key: &str) -> Result<Option<CacheEntry>, ProviderError> {
    match CacheEntry::get_by_key(&mut *db, key).await {
        Ok(entry) => Ok(Some(entry)),
        Err(error) if error.is_record_not_found() => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn deserialize_entry<T: DeserializeOwned>(entry: &CacheEntry) -> Result<T, ProviderError> {
    serde_json::from_str(&entry.payload)
        .map_err(anyhow::Error::from)
        .map_err(Into::into)
}

pub async fn get_fresh<T>(db: &mut Db, key: &str, ttl_secs: i64) -> Result<Option<T>, ProviderError>
where
    T: DeserializeOwned,
{
    let now = unix_now();
    match load_entry(db, key).await? {
        Some(entry) if now - entry.fetched_at < ttl_secs => deserialize_entry(&entry).map(Some),
        _ => Ok(None),
    }
}

pub async fn put<T: Serialize>(db: &mut Db, key: &str, value: &T) -> Result<(), ProviderError> {
    CacheEntry::upsert_by_key(key)
        .payload(serde_json::to_string(value).map_err(anyhow::Error::from)?)
        .fetched_at(unix_now())
        .exec(&mut *db)
        .await?;
    Ok(())
}

pub async fn cached<T, F, Fut>(
    db: &mut Db,
    key: &str,
    ttl_secs: i64,
    fetch: F,
) -> Result<T, ProviderError>
where
    T: Serialize + DeserializeOwned,
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<T, ProviderError>>,
{
    let now = unix_now();
    let entry = load_entry(db, key).await?;

    if let Some(entry) = entry
        .as_ref()
        .filter(|entry| now - entry.fetched_at < ttl_secs)
    {
        return deserialize_entry(entry);
    }

    match fetch().await {
        Ok(value) => {
            put(db, key, &value).await?;
            Ok(value)
        }
        Err(ProviderError::RateLimited) => entry
            .as_ref()
            .map(deserialize_entry)
            .unwrap_or(Err(ProviderError::RateLimited)),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
pub(crate) async fn memory_db() -> Db {
    let db = Db::builder()
        .models(toasty::models!(CacheEntry))
        .connect("sqlite::memory:")
        .await
        .unwrap();
    db.push_schema().await.unwrap();
    db
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::{Deserialize, Serialize};

    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
    struct Payload(String);

    #[tokio::test]
    async fn fresh_values_are_reused_and_stale_values_survive_rate_limits() {
        let mut db = memory_db().await;
        let first: Payload = cached(&mut db, "fresh", 60, || async {
            Ok(Payload("cached".into()))
        })
        .await
        .unwrap();
        assert_eq!(first, Payload("cached".into()));
        let again: Payload = cached(&mut db, "fresh", 60, || async {
            Ok(Payload("unexpected".into()))
        })
        .await
        .unwrap();
        assert_eq!(again, first);

        CacheEntry::upsert_by_key("stale")
            .payload(serde_json::to_string(&Payload("old".into())).unwrap())
            .fetched_at(unix_now() - 3600)
            .exec(&mut db)
            .await
            .unwrap();
        let stale: Payload = cached(&mut db, "stale", 60, || async {
            Err(ProviderError::RateLimited)
        })
        .await
        .unwrap();
        assert_eq!(stale, Payload("old".into()));
    }
}
