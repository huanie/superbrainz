use std::future::Future;

use serde::{Serialize, de::DeserializeOwned};
use toasty::Db;

use super::provider::ProviderError;
use crate::features::unix_now;

#[derive(Debug, toasty::Model)]
pub struct CacheEntry {
    #[key]
    pub key: String,
    pub payload: String,
    pub fetched_at: i64,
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
        Some(entry) if now - entry.fetched_at < ttl_secs => match deserialize_entry(&entry) {
            Ok(value) => Ok(Some(value)),
            Err(error) => {
                log::warn!("evicting corrupt cache entry {key:?}: {error}");
                let _ = remove(db, key).await;
                Ok(None)
            }
        },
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

pub async fn remove(db: &mut Db, key: &str) -> Result<(), ProviderError> {
    match CacheEntry::get_by_key(&mut *db, key).await {
        Ok(entry) => {
            entry.delete().exec(&mut *db).await?;
            Ok(())
        }
        Err(error) if error.is_record_not_found() => Ok(()),
        Err(error) => Err(error.into()),
    }
}

fn escape_sql_like(prefix: &str) -> String {
    let mut out = String::with_capacity(prefix.len());
    for ch in prefix.chars() {
        match ch {
            '\'' => out.push_str("''"),
            '\\' => out.push_str("\\\\"),
            '%' => out.push_str("\\%"),
            '_' => out.push_str("\\_"),
            _ => out.push(ch),
        }
    }
    out
}

pub async fn remove_prefix(db: &mut Db, prefix: &str) -> Result<(), ProviderError> {
    let escaped = escape_sql_like(prefix);
    let sql = format!("DELETE FROM cache_entries WHERE key LIKE '{escaped}%' ESCAPE '\\';");
    toasty::sql::query(sql).exec(&mut *db).await?;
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

    if let Some(fresh_entry) = entry
        .as_ref()
        .filter(|entry| now - entry.fetched_at < ttl_secs)
    {
        match deserialize_entry(fresh_entry) {
            Ok(value) => return Ok(value),
            Err(error) => {
                log::warn!("evicting corrupt cache entry {key:?}: {error}");
                let _ = remove(db, key).await;
            }
        }
    }

    match fetch().await {
        Ok(value) => {
            let _ = put(db, key, &value).await;
            Ok(value)
        }
        Err(error @ (ProviderError::RateLimited | ProviderError::Upstream(_))) => {
            match entry.as_ref().map(deserialize_entry) {
                Some(Ok(value)) => Ok(value),
                _ => Err(error),
            }
        }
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

        let stale_upstream: Payload = cached(&mut db, "stale", 60, || async {
            Err(ProviderError::Upstream(anyhow::anyhow!("boom")))
        })
        .await
        .unwrap();
        assert_eq!(stale_upstream, Payload("old".into()));

        let not_found = cached::<Payload, _, _>(&mut db, "stale", 60, || async {
            Err(ProviderError::NotFound)
        })
        .await
        .unwrap_err();
        assert!(matches!(not_found, ProviderError::NotFound));

        let invalid = cached::<Payload, _, _>(&mut db, "stale", 60, || async {
            Err(ProviderError::InvalidQuery("bad".into()))
        })
        .await
        .unwrap_err();
        assert!(matches!(invalid, ProviderError::InvalidQuery(_)));

        let missing_upstream = cached::<Payload, _, _>(&mut db, "missing", 60, || async {
            Err(ProviderError::Upstream(anyhow::anyhow!("boom")))
        })
        .await
        .unwrap_err();
        assert!(matches!(missing_upstream, ProviderError::Upstream(_)));

        remove(&mut db, "fresh").await.unwrap();
        assert!(get_fresh::<Payload>(&mut db, "fresh", 60).await.unwrap().is_none());
        remove(&mut db, "missing-key").await.unwrap();
    }

    #[tokio::test]
    async fn corrupt_cache_rows_self_heal_and_remove_prefix_evicts_all_matching_keys() {
        let mut db = memory_db().await;
        CacheEntry::upsert_by_key("corrupt")
            .payload("{not-valid-json".to_owned())
            .fetched_at(unix_now())
            .exec(&mut db)
            .await
            .unwrap();

        assert!(
            get_fresh::<Payload>(&mut db, "corrupt", 60)
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            CacheEntry::get_by_key(&mut db, "corrupt")
                .await
                .unwrap_err()
                .is_record_not_found()
        );

        CacheEntry::upsert_by_key("corrupt-2")
            .payload("{still-bad".to_owned())
            .fetched_at(unix_now())
            .exec(&mut db)
            .await
            .unwrap();
        let recovered: Payload = cached(&mut db, "corrupt-2", 60, || async {
            Ok(Payload("refetched".into()))
        })
        .await
        .unwrap();
        assert_eq!(recovered, Payload("refetched".into()));

        put(&mut db, "critiquebrainz-reviews:rg-1:popularity:10:0", &Payload("p0".into()))
            .await
            .unwrap();
        put(&mut db, "critiquebrainz-reviews:rg-1:popularity:10:10", &Payload("p10".into()))
            .await
            .unwrap();
        put(&mut db, "critiquebrainz-reviews:rg-2:popularity:10:0", &Payload("other".into()))
            .await
            .unwrap();

        remove_prefix(&mut db, "critiquebrainz-reviews:rg-1:")
            .await
            .unwrap();
        assert!(
            get_fresh::<Payload>(&mut db, "critiquebrainz-reviews:rg-1:popularity:10:0", 60)
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            get_fresh::<Payload>(&mut db, "critiquebrainz-reviews:rg-1:popularity:10:10", 60)
                .await
                .unwrap()
                .is_none()
        );
        assert_eq!(
            get_fresh::<Payload>(&mut db, "critiquebrainz-reviews:rg-2:popularity:10:0", 60)
                .await
                .unwrap(),
            Some(Payload("other".into()))
        );
    }
}
