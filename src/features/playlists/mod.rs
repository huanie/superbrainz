pub mod model;

use std::{
    cmp::Ordering,
    collections::{HashMap, HashSet},
};

use nsh_core::prelude::*;
use toasty::{Db, Executor, stmt};

use self::model::{Playlist, PlaylistEntry, Song, new_uuid};
use crate::features::{
    catalog::{
        self,
        types::{RecordingHit, ReleaseDetails, ReleaseGroupSummary, Track},
    },
    non_empty, unix_now,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SongInput {
    pub song_key: String,
    pub recording_id: Option<String>,
    pub title: String,
    pub artist: String,
    pub album_artist: Option<String>,
    pub album: Option<String>,
    pub track_number: Option<i64>,
    pub disc_number: Option<i64>,
    pub release_date: Option<String>,
    pub length_ms: Option<i64>,
    pub release_id: Option<String>,
    pub release_group_id: Option<String>,
    pub cover_art_url: Option<String>,
}

impl SongInput {
    pub fn from_recording_hit(hit: &RecordingHit) -> Self {
        Self {
            song_key: format!("mb:{}", hit.id),
            recording_id: Some(hit.id.clone()),
            title: hit.title.clone(),
            artist: hit.artist_credit.clone(),
            album_artist: None,
            album: hit.release_title.as_deref().and_then(non_empty),
            track_number: None,
            disc_number: None,
            release_date: None,
            length_ms: hit.length.and_then(|v| i64::try_from(v).ok()),
            release_id: hit.release_id.as_deref().and_then(non_empty),
            release_group_id: hit.release_group_id.as_deref().and_then(non_empty),
            cover_art_url: hit.cover_art_url.as_deref().and_then(non_empty),
        }
    }

    pub fn from_release_track(
        release: &ReleaseDetails,
        release_group: &ReleaseGroupSummary,
        disc_position: Option<u64>,
        track: &Track,
    ) -> Option<Self> {
        let recording_id = track.recording_id.as_deref().and_then(non_empty)?;
        Some(Self {
            song_key: format!("mb:{recording_id}"),
            recording_id: Some(recording_id),
            title: track.title.clone(),
            artist: release.artist_credit.clone(),
            album_artist: non_empty(&release.artist_credit),
            album: non_empty(&release.title),
            track_number: track
                .number
                .as_deref()
                .and_then(|n| n.trim().parse::<i64>().ok()),
            disc_number: disc_position.and_then(|p| i64::try_from(p).ok()),
            release_date: release
                .date
                .as_deref()
                .and_then(non_empty)
                .or_else(|| release_group.first_release_date.as_deref().and_then(non_empty)),
            length_ms: track.length.and_then(|v| i64::try_from(v).ok()),
            release_id: non_empty(&release.id),
            release_group_id: non_empty(&release_group.id),
            cover_art_url: non_empty(&release.cover_art_url),
        })
    }

    pub fn from_playlist_track(track: &PlaylistTrack) -> Self {
        Self {
            song_key: track.song_key.clone(),
            recording_id: track.recording_id.clone(),
            title: track.title.clone(),
            artist: track.artist.clone(),
            album_artist: track.album_artist.clone(),
            album: track.album.clone(),
            track_number: track.track_number,
            disc_number: track.disc_number,
            release_date: track.release_date.clone(),
            length_ms: track.length_ms,
            release_id: track.release_id.clone(),
            release_group_id: track.release_group_id.clone(),
            cover_art_url: track.cover_art_url.clone(),
        }
    }

    pub fn from_release(release: &ReleaseDetails, release_group: &ReleaseGroupSummary) -> Vec<Self> {
        let mut songs = Vec::new();
        for disc in &release.discs {
            for track in &disc.tracks {
                if let Some(song) =
                    Self::from_release_track(release, release_group, disc.position, track)
                {
                    songs.push(song);
                }
            }
        }
        songs
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaylistSummary {
    pub id: String,
    pub name: String,
    pub description: String,
    pub created_at: i64,
    pub updated_at: i64,
    pub sort_order: i64,
    pub song_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaylistTrack {
    pub song_id: String,
    pub song_key: String,
    pub recording_id: Option<String>,
    pub title: String,
    pub artist: String,
    pub album_artist: Option<String>,
    pub album: Option<String>,
    pub track_number: Option<i64>,
    pub disc_number: Option<i64>,
    pub release_date: Option<String>,
    pub length_ms: Option<i64>,
    pub release_id: Option<String>,
    pub release_group_id: Option<String>,
    pub cover_art_url: Option<String>,
    pub added_at: i64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum SortField {
    #[default]
    Added,
    Title,
    Artist,
    Album,
    Track,
    Date,
}

impl SortField {
    pub fn label(self) -> &'static str {
        match self {
            Self::Added => "Added",
            Self::Title => "Title",
            Self::Artist => "Artist",
            Self::Album => "Album",
            Self::Track => "Track",
            Self::Date => "Date",
        }
    }

    pub fn default_dir(self) -> SortDir {
        match self {
            Self::Added => SortDir::Asc,
            Self::Title | Self::Artist | Self::Album | Self::Track | Self::Date => SortDir::Asc,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum SortDir {
    #[default]
    Asc,
    Desc,
}

impl SortDir {
    pub fn flipped(self) -> Self {
        match self {
            Self::Asc => Self::Desc,
            Self::Desc => Self::Asc,
        }
    }

    pub fn indicator(self) -> &'static str {
        match self {
            Self::Asc => "↑",
            Self::Desc => "↓",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddOutcome {
    Added,
    AlreadyPresent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BatchAddOutcome {
    pub added: usize,
    pub already_present: usize,
}

/// Formats a Unix timestamp in seconds as `YYYY-MM-DD`.
pub fn format_unix_date(ts: i64) -> String {
    if ts <= 0 {
        return "—".to_owned();
    }
    let days = ts.div_euclid(86_400);
    // Howard Hinnant civil_from_days
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = y + if m <= 2 { 1 } else { 0 };
    format!("{y:04}-{m:02}-{d:02}")
}

fn apply_dir(ord: Ordering, dir: SortDir) -> Ordering {
    match dir {
        SortDir::Asc => ord,
        SortDir::Desc => ord.reverse(),
    }
}

fn cmp_ci(a: &str, b: &str) -> Ordering {
    let a_chars = a.trim().chars().flat_map(char::to_lowercase);
    let b_chars = b.trim().chars().flat_map(char::to_lowercase);
    a_chars.cmp(b_chars).then_with(|| a.cmp(b))
}

fn non_empty_ref(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|s| !s.is_empty())
}

fn cmp_opt<T>(
    a: Option<T>,
    b: Option<T>,
    dir: SortDir,
    cmp: impl FnOnce(T, T) -> Ordering,
) -> Ordering {
    match (a, b) {
        (Some(a), Some(b)) => apply_dir(cmp(a, b), dir),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

/// Sorts playlist tracks by the requested field and direction, placing missing optional tags last.
pub fn sort_tracks(tracks: &mut [PlaylistTrack], field: SortField, dir: SortDir) {
    tracks.sort_by(|a, b| {
        let primary = match field {
            SortField::Added => apply_dir(a.added_at.cmp(&b.added_at), dir),
            SortField::Title => apply_dir(cmp_ci(&a.title, &b.title), dir),
            SortField::Artist => apply_dir(cmp_ci(&a.artist, &b.artist), dir),
            SortField::Album => cmp_opt(
                non_empty_ref(a.album.as_deref()),
                non_empty_ref(b.album.as_deref()),
                dir,
                cmp_ci,
            ),
            SortField::Track => cmp_opt(
                a.track_number.map(|t| (a.disc_number.unwrap_or(1), t)),
                b.track_number.map(|t| (b.disc_number.unwrap_or(1), t)),
                dir,
                |x, y| x.cmp(&y),
            ),
            SortField::Date => cmp_opt(
                non_empty_ref(a.release_date.as_deref()),
                non_empty_ref(b.release_date.as_deref()),
                dir,
                str::cmp,
            ),
        };
        primary
            .then_with(|| match field {
                SortField::Added => cmp_opt(
                    non_empty_ref(a.album.as_deref()),
                    non_empty_ref(b.album.as_deref()),
                    SortDir::Asc,
                    cmp_ci,
                )
                .then_with(|| {
                    cmp_opt(
                        a.track_number.map(|t| (a.disc_number.unwrap_or(1), t)),
                        b.track_number.map(|t| (b.disc_number.unwrap_or(1), t)),
                        SortDir::Asc,
                        |x, y| x.cmp(&y),
                    )
                }),
                _ => Ordering::Equal,
            })
            .then_with(|| cmp_ci(&a.title, &b.title))
            .then_with(|| cmp_ci(&a.artist, &b.artist))
            .then_with(|| a.song_id.cmp(&b.song_id))
    });
}

fn col_str(fields: &[stmt::Value], idx: usize, name: &str) -> anyhow::Result<String> {
    fields
        .get(idx)
        .and_then(stmt::Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| anyhow::anyhow!("expected string column {name}"))
}

fn col_opt_str(fields: &[stmt::Value], idx: usize) -> Option<String> {
    match fields.get(idx) {
        Some(stmt::Value::String(v)) => Some(v.clone()),
        _ => None,
    }
}

fn col_i64(fields: &[stmt::Value], idx: usize, name: &str) -> anyhow::Result<i64> {
    match fields.get(idx) {
        Some(stmt::Value::I64(v)) => Ok(*v),
        Some(stmt::Value::I32(v)) => Ok(i64::from(*v)),
        _ => Err(anyhow::anyhow!("expected integer column {name}")),
    }
}

fn col_opt_i64(fields: &[stmt::Value], idx: usize) -> Option<i64> {
    match fields.get(idx) {
        Some(stmt::Value::I64(v)) => Some(*v),
        Some(stmt::Value::I32(v)) => Some(i64::from(*v)),
        _ => None,
    }
}

fn decode_track_row_with_added(
    fields: &[stmt::Value],
    added_at: i64,
) -> anyhow::Result<PlaylistTrack> {
    Ok(PlaylistTrack {
        song_id: col_str(fields, 0, "song_id")?,
        song_key: col_str(fields, 1, "song_key")?,
        recording_id: col_opt_str(fields, 2),
        title: col_str(fields, 3, "title")?,
        artist: col_str(fields, 4, "artist")?,
        album_artist: col_opt_str(fields, 5),
        album: col_opt_str(fields, 6),
        track_number: col_opt_i64(fields, 7),
        disc_number: col_opt_i64(fields, 8),
        release_date: col_opt_str(fields, 9),
        length_ms: col_opt_i64(fields, 10),
        release_id: col_opt_str(fields, 11),
        release_group_id: col_opt_str(fields, 12),
        cover_art_url: col_opt_str(fields, 13),
        added_at,
    })
}

fn decode_track_row(row: stmt::Value) -> anyhow::Result<PlaylistTrack> {
    let record = row.into_record();
    let f = &record.fields;
    let added_at = col_i64(f, 14, "added_at")?;
    decode_track_row_with_added(f, added_at)
}

fn decode_all_songs_row(row: stmt::Value) -> anyhow::Result<PlaylistTrack> {
    let record = row.into_record();
    let f = &record.fields;
    let lib_added = col_opt_i64(f, 14);
    let pl_added = col_opt_i64(f, 15);
    let added_at = match (lib_added, pl_added) {
        (Some(a), Some(b)) => a.min(b),
        (Some(a), None) => a,
        (None, Some(b)) => b,
        (None, None) => return Err(anyhow::anyhow!("expected added_at timestamp")),
    };
    decode_track_row_with_added(f, added_at)
}

const TRACK_COL_TYPES: [stmt::Type; 15] = [
    stmt::Type::String,
    stmt::Type::String,
    stmt::Type::String,
    stmt::Type::String,
    stmt::Type::String,
    stmt::Type::String,
    stmt::Type::String,
    stmt::Type::I64,
    stmt::Type::I64,
    stmt::Type::String,
    stmt::Type::I64,
    stmt::Type::String,
    stmt::Type::String,
    stmt::Type::String,
    stmt::Type::I64,
];

fn validate_playlist_name(name: &str) -> anyhow::Result<String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        anyhow::bail!("Playlist name cannot be empty");
    }
    Ok(trimmed.to_owned())
}

pub async fn list_playlists_db(db: &mut Db) -> anyhow::Result<Vec<PlaylistSummary>> {
    let rows = toasty::sql::query(
        "SELECT p.id, p.name, p.description, p.created_at, p.updated_at, p.sort_order, COUNT(pe.id) \
         FROM playlists p \
         LEFT JOIN playlist_entries pe ON pe.playlist_id = p.id \
         GROUP BY p.id, p.name, p.description, p.created_at, p.updated_at, p.sort_order \
         ORDER BY p.sort_order ASC, p.created_at ASC, p.id ASC",
    )
    .column_types([
        stmt::Type::String,
        stmt::Type::String,
        stmt::Type::String,
        stmt::Type::I64,
        stmt::Type::I64,
        stmt::Type::I64,
        stmt::Type::I64,
    ])
    .exec(db)
    .await?;

    rows.into_iter()
        .map(|row| {
            let record = row.into_record();
            let f = &record.fields;
            let count = col_i64(f, 6, "song_count")?.max(0) as usize;
            Ok(PlaylistSummary {
                id: col_str(f, 0, "id")?,
                name: col_str(f, 1, "name")?,
                description: col_str(f, 2, "description")?,
                created_at: col_i64(f, 3, "created_at")?,
                updated_at: col_i64(f, 4, "updated_at")?,
                sort_order: col_i64(f, 5, "sort_order")?,
                song_count: count,
            })
        })
        .collect()
}

async fn create_playlist_in_tx(
    tx: &mut dyn Executor,
    name: &str,
    description: &str,
    now: i64,
) -> anyhow::Result<PlaylistSummary> {
    let clean_name = validate_playlist_name(name)?;
    let clean_desc = description.trim().to_owned();
    let id = new_uuid()?;
    let next_rows = toasty::sql::query("SELECT COALESCE(MAX(sort_order), -1) + 1 FROM playlists")
        .column_types([stmt::Type::I64])
        .exec(&mut *tx)
        .await?;
    let sort_order = next_rows
        .into_iter()
        .next()
        .map(|r| col_i64(&r.into_record().fields, 0, "sort_order"))
        .transpose()?
        .unwrap_or(0);

    Playlist::create()
        .id(&id)
        .name(&clean_name)
        .description(&clean_desc)
        .created_at(now)
        .updated_at(now)
        .sort_order(sort_order)
        .exec(tx)
        .await?;

    Ok(PlaylistSummary {
        id,
        name: clean_name,
        description: clean_desc,
        created_at: now,
        updated_at: now,
        sort_order,
        song_count: 0,
    })
}

pub async fn create_playlist_db(
    db: &mut Db,
    name: &str,
    description: &str,
) -> anyhow::Result<PlaylistSummary> {
    let mut tx = db.transaction_builder().begin().await?;
    let summary = create_playlist_in_tx(&mut tx, name, description, unix_now()).await?;
    tx.commit().await?;
    Ok(summary)
}

/// Computes a reordered ID list with `moving_id` placed at `target_index`, or `None` if unchanged.
pub fn reorder_ids(ids: &[String], moving_id: &str, target_index: usize) -> Option<Vec<String>> {
    let from = ids.iter().position(|id| id == moving_id)?;
    let mut next = ids.to_vec();
    let item = next.remove(from);
    let clamped = target_index.min(next.len());
    next.insert(clamped, item);
    if next == ids { None } else { Some(next) }
}

/// Computes a reordered ID list with `moving_id` placed at insertion `slot` (`0..=ids.len()`),
/// or `None` if dropping at `slot` leaves the order unchanged.
pub fn move_to_slot(ids: &[String], moving_id: &str, slot: usize) -> Option<Vec<String>> {
    let from = ids.iter().position(|id| id == moving_id)?;
    let slot = slot.min(ids.len());
    if slot == from || slot == from + 1 {
        return None;
    }
    let target = if slot > from { slot - 1 } else { slot };
    reorder_ids(ids, moving_id, target)
}

/// Moves `playlist_id` up (`delta = -1`) or down (`delta = 1`) in `ids`.
pub fn move_playlist_by(ids: &[String], playlist_id: &str, delta: isize) -> Option<Vec<String>> {
    let pos = ids.iter().position(|id| id == playlist_id)?;
    let target = pos as isize + delta;
    if target < 0 || target >= ids.len() as isize || target == pos as isize {
        return None;
    }
    reorder_ids(ids, playlist_id, target as usize)
}

pub async fn reorder_playlists_db(db: &mut Db, ordered_ids: &[String]) -> anyhow::Result<()> {
    let mut tx = db.transaction_builder().begin().await?;
    for (idx, id) in ordered_ids.iter().enumerate() {
        toasty::sql::statement("UPDATE playlists SET sort_order = ?1 WHERE id = ?2")
            .bind(idx as i64)
            .bind(id.as_str())
            .exec(&mut tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}

pub async fn rename_playlist_db(
    db: &mut Db,
    playlist_id: &str,
    new_name: &str,
) -> anyhow::Result<()> {
    let clean_name = validate_playlist_name(new_name)?;
    let now = unix_now();
    let updated = toasty::sql::statement(
        "UPDATE playlists SET name = ?1, updated_at = ?2 WHERE id = ?3",
    )
    .bind(clean_name)
    .bind(now)
    .bind(playlist_id)
    .exec(db)
    .await?;

    if updated == 0 {
        anyhow::bail!("Playlist not found");
    }
    Ok(())
}

pub async fn delete_playlist_db(db: &mut Db, playlist_id: &str) -> anyhow::Result<()> {
    let mut tx = db.transaction_builder().begin().await?;
    toasty::sql::statement("DELETE FROM playlist_entries WHERE playlist_id = ?1")
        .bind(playlist_id)
        .exec(&mut tx)
        .await?;
    toasty::sql::statement("DELETE FROM playlists WHERE id = ?1")
        .bind(playlist_id)
        .exec(&mut tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

async fn insert_song_in_tx(
    tx: &mut dyn Executor,
    input: &SongInput,
    now: i64,
) -> anyhow::Result<String> {
    let existing = toasty::sql::query("SELECT id FROM songs WHERE song_key = ?1 LIMIT 1")
        .bind(input.song_key.as_str())
        .column_types([stmt::Type::String])
        .exec(&mut *tx)
        .await?;

    if let Some(row) = existing.into_iter().next() {
        let record = row.into_record();
        return col_str(&record.fields, 0, "id");
    }

    let song_id = new_uuid()?;
    let mut create = Song::create()
        .id(&song_id)
        .song_key(&input.song_key)
        .title(&input.title)
        .artist(&input.artist)
        .updated_at(now);
    if let Some(v) = input.recording_id.as_deref() {
        create = create.recording_id(v);
    }
    if let Some(v) = input.album_artist.as_deref() {
        create = create.album_artist(v);
    }
    if let Some(v) = input.album.as_deref() {
        create = create.album(v);
    }
    if let Some(v) = input.track_number {
        create = create.track_number(v);
    }
    if let Some(v) = input.disc_number {
        create = create.disc_number(v);
    }
    if let Some(v) = input.release_date.as_deref() {
        create = create.release_date(v);
    }
    if let Some(v) = input.length_ms {
        create = create.length_ms(v);
    }
    if let Some(v) = input.release_id.as_deref() {
        create = create.release_id(v);
    }
    if let Some(v) = input.release_group_id.as_deref() {
        create = create.release_group_id(v);
    }
    if let Some(v) = input.cover_art_url.as_deref() {
        create = create.cover_art_url(v);
    }
    create.exec(tx).await?;
    Ok(song_id)
}

async fn add_songs_to_playlist_in_tx(
    tx: &mut dyn Executor,
    playlist_id: &str,
    inputs: &[SongInput],
    now: i64,
) -> anyhow::Result<BatchAddOutcome> {
    let mut added = 0_usize;
    let mut already_present = 0_usize;
    let mut seen_keys = HashSet::new();

    for input in inputs {
        if !seen_keys.insert(input.song_key.as_str()) {
            continue;
        }
        let song_id = insert_song_in_tx(&mut *tx, input, now).await?;
        let entry_exists = toasty::sql::query(
            "SELECT 1 FROM playlist_entries WHERE playlist_id = ?1 AND song_id = ?2 LIMIT 1",
        )
        .bind(playlist_id)
        .bind(song_id.as_str())
        .column_types([stmt::Type::I64])
        .exec(&mut *tx)
        .await?;

        if !entry_exists.is_empty() {
            already_present += 1;
            continue;
        }

        let entry_id = new_uuid()?;
        PlaylistEntry::create()
            .id(&entry_id)
            .playlist_id(playlist_id)
            .song_id(&song_id)
            .added_at(now)
            .exec(&mut *tx)
            .await?;
        added += 1;
    }

    if added > 0 {
        toasty::sql::statement("UPDATE playlists SET updated_at = ?1 WHERE id = ?2")
            .bind(now)
            .bind(playlist_id)
            .exec(&mut *tx)
            .await?;
    }

    Ok(BatchAddOutcome {
        added,
        already_present,
    })
}

pub async fn add_song_db(
    db: &mut Db,
    playlist_id: &str,
    input: &SongInput,
) -> anyhow::Result<AddOutcome> {
    let outcome = add_songs_to_playlist_db(db, playlist_id, std::slice::from_ref(input)).await?;
    if outcome.added > 0 {
        Ok(AddOutcome::Added)
    } else {
        Ok(AddOutcome::AlreadyPresent)
    }
}

pub async fn add_songs_to_playlist_db(
    db: &mut Db,
    playlist_id: &str,
    inputs: &[SongInput],
) -> anyhow::Result<BatchAddOutcome> {
    let mut tx = db.transaction_builder().begin().await?;
    let pl_exists = toasty::sql::query("SELECT 1 FROM playlists WHERE id = ?1 LIMIT 1")
        .bind(playlist_id)
        .column_types([stmt::Type::I64])
        .exec(&mut tx)
        .await?;
    if pl_exists.is_empty() {
        anyhow::bail!("Playlist not found");
    }

    let outcome = add_songs_to_playlist_in_tx(&mut tx, playlist_id, inputs, unix_now()).await?;
    tx.commit().await?;
    Ok(outcome)
}

pub async fn create_playlist_and_add_songs_db(
    db: &mut Db,
    name: &str,
    inputs: &[SongInput],
) -> anyhow::Result<(PlaylistSummary, BatchAddOutcome)> {
    let mut tx = db.transaction_builder().begin().await?;
    let now = unix_now();
    let mut summary = create_playlist_in_tx(&mut tx, name, "", now).await?;
    let outcome = add_songs_to_playlist_in_tx(&mut tx, &summary.id, inputs, now).await?;
    summary.song_count = outcome.added;
    tx.commit().await?;
    Ok((summary, outcome))
}

pub async fn toggle_song_in_library_db(db: &mut Db, input: &SongInput) -> anyhow::Result<bool> {
    let mut tx = db.transaction_builder().begin().await?;
    let now = unix_now();
    let song_id = insert_song_in_tx(&mut tx, input, now).await?;
    let rows = toasty::sql::query("SELECT library_added_at FROM songs WHERE id = ?1 LIMIT 1")
        .bind(song_id.as_str())
        .column_types([stmt::Type::I64])
        .exec(&mut tx)
        .await?;
    let currently_in = rows
        .into_iter()
        .next()
        .and_then(|row| col_opt_i64(&row.into_record().fields, 0))
        .is_some();

    let next_in = if currently_in {
        toasty::sql::statement("UPDATE songs SET library_added_at = NULL WHERE id = ?1")
            .bind(song_id.as_str())
            .exec(&mut tx)
            .await?;
        false
    } else {
        toasty::sql::statement(
            "UPDATE songs SET library_added_at = ?1, updated_at = ?1 WHERE id = ?2",
        )
        .bind(now)
        .bind(song_id.as_str())
        .exec(&mut tx)
        .await?;
        true
    };
    tx.commit().await?;
    Ok(next_in)
}

pub async fn add_songs_to_library_db(
    db: &mut Db,
    inputs: &[SongInput],
) -> anyhow::Result<BatchAddOutcome> {
    let mut tx = db.transaction_builder().begin().await?;
    let now = unix_now();
    let mut added = 0_usize;
    let mut already_present = 0_usize;
    let mut seen_keys = HashSet::new();

    for input in inputs {
        if !seen_keys.insert(input.song_key.as_str()) {
            continue;
        }
        let song_id = insert_song_in_tx(&mut tx, input, now).await?;
        let rows = toasty::sql::query("SELECT library_added_at FROM songs WHERE id = ?1 LIMIT 1")
            .bind(song_id.as_str())
            .column_types([stmt::Type::I64])
            .exec(&mut tx)
            .await?;
        let already = rows
            .into_iter()
            .next()
            .and_then(|row| col_opt_i64(&row.into_record().fields, 0))
            .is_some();
        if already {
            already_present += 1;
            continue;
        }
        toasty::sql::statement(
            "UPDATE songs SET library_added_at = ?1, updated_at = ?1 WHERE id = ?2",
        )
        .bind(now)
        .bind(song_id.as_str())
        .exec(&mut tx)
        .await?;
        added += 1;
    }

    tx.commit().await?;
    Ok(BatchAddOutcome {
        added,
        already_present,
    })
}

pub async fn remove_song_from_all_db(db: &mut Db, song_id: &str) -> anyhow::Result<()> {
    let mut tx = db.transaction_builder().begin().await?;
    let now = unix_now();
    toasty::sql::statement(
        "UPDATE playlists SET updated_at = ?1 \
         WHERE id IN (SELECT playlist_id FROM playlist_entries WHERE song_id = ?2)",
    )
    .bind(now)
    .bind(song_id)
    .exec(&mut tx)
    .await?;
    toasty::sql::statement("DELETE FROM playlist_entries WHERE song_id = ?1")
        .bind(song_id)
        .exec(&mut tx)
        .await?;
    toasty::sql::statement("UPDATE songs SET library_added_at = NULL WHERE id = ?1")
        .bind(song_id)
        .exec(&mut tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

pub async fn remove_entry_db(db: &mut Db, playlist_id: &str, song_id: &str) -> anyhow::Result<()> {
    let mut tx = db.transaction_builder().begin().await?;
    let removed = toasty::sql::statement(
        "DELETE FROM playlist_entries WHERE playlist_id = ?1 AND song_id = ?2",
    )
    .bind(playlist_id)
    .bind(song_id)
    .exec(&mut tx)
    .await?;
    if removed > 0 {
        toasty::sql::statement("UPDATE playlists SET updated_at = ?1 WHERE id = ?2")
            .bind(unix_now())
            .bind(playlist_id)
            .exec(&mut tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}

pub async fn toggle_song_db(
    db: &mut Db,
    playlist_id: &str,
    input: &SongInput,
) -> anyhow::Result<bool> {
    let existing = toasty::sql::query(
        "SELECT pe.song_id FROM playlist_entries pe \
         INNER JOIN songs s ON s.id = pe.song_id \
         WHERE pe.playlist_id = ?1 AND s.song_key = ?2 LIMIT 1",
    )
    .bind(playlist_id)
    .bind(input.song_key.as_str())
    .column_types([stmt::Type::String])
    .exec(db)
    .await?;

    if let Some(row) = existing.into_iter().next() {
        let record = row.into_record();
        let song_id = col_str(&record.fields, 0, "song_id")?;
        remove_entry_db(db, playlist_id, &song_id).await?;
        Ok(false)
    } else {
        add_song_db(db, playlist_id, input).await?;
        Ok(true)
    }
}

pub async fn playlist_tracks_db(
    db: &mut Db,
    playlist_id: &str,
    sort: SortField,
    dir: SortDir,
) -> anyhow::Result<Option<(PlaylistSummary, Vec<PlaylistTrack>)>> {
    let pl_rows = toasty::sql::query(
        "SELECT id, name, description, created_at, updated_at, sort_order FROM playlists WHERE id = ?1 LIMIT 1",
    )
    .bind(playlist_id)
    .column_types([
        stmt::Type::String,
        stmt::Type::String,
        stmt::Type::String,
        stmt::Type::I64,
        stmt::Type::I64,
        stmt::Type::I64,
    ])
    .exec(db)
    .await?;

    let Some(pl_row) = pl_rows.into_iter().next() else {
        return Ok(None);
    };
    let pl_record = pl_row.into_record();
    let pf = &pl_record.fields;

    let rows = toasty::sql::query(
        "SELECT s.id, s.song_key, s.recording_id, s.title, s.artist, s.album_artist, \
                s.album, s.track_number, s.disc_number, s.release_date, s.length_ms, \
                s.release_id, s.release_group_id, s.cover_art_url, pe.added_at \
         FROM playlist_entries pe \
         INNER JOIN songs s ON s.id = pe.song_id \
         WHERE pe.playlist_id = ?1",
    )
    .bind(playlist_id)
    .column_types(TRACK_COL_TYPES)
    .exec(db)
    .await?;

    let mut tracks = rows
        .into_iter()
        .map(decode_track_row)
        .collect::<anyhow::Result<Vec<_>>>()?;
    sort_tracks(&mut tracks, sort, dir);

    let summary = PlaylistSummary {
        id: col_str(pf, 0, "id")?,
        name: col_str(pf, 1, "name")?,
        description: col_str(pf, 2, "description")?,
        created_at: col_i64(pf, 3, "created_at")?,
        updated_at: col_i64(pf, 4, "updated_at")?,
        sort_order: col_i64(pf, 5, "sort_order")?,
        song_count: tracks.len(),
    };
    Ok(Some((summary, tracks)))
}

const ALL_SONGS_COL_TYPES: [stmt::Type; 16] = [
    stmt::Type::String,
    stmt::Type::String,
    stmt::Type::String,
    stmt::Type::String,
    stmt::Type::String,
    stmt::Type::String,
    stmt::Type::String,
    stmt::Type::I64,
    stmt::Type::I64,
    stmt::Type::String,
    stmt::Type::I64,
    stmt::Type::String,
    stmt::Type::String,
    stmt::Type::String,
    stmt::Type::I64,
    stmt::Type::I64,
];

pub async fn all_songs_db(
    db: &mut Db,
    sort: SortField,
    dir: SortDir,
) -> anyhow::Result<Vec<PlaylistTrack>> {
    let rows = toasty::sql::query(
        "SELECT s.id, s.song_key, s.recording_id, s.title, s.artist, s.album_artist, \
                s.album, s.track_number, s.disc_number, s.release_date, s.length_ms, \
                s.release_id, s.release_group_id, s.cover_art_url, \
                s.library_added_at, MIN(pe.added_at) \
         FROM songs s \
         LEFT JOIN playlist_entries pe ON pe.song_id = s.id \
         WHERE s.library_added_at IS NOT NULL OR pe.id IS NOT NULL \
         GROUP BY s.id, s.song_key, s.recording_id, s.title, s.artist, s.album_artist, \
                  s.album, s.track_number, s.disc_number, s.release_date, s.length_ms, \
                  s.release_id, s.release_group_id, s.cover_art_url, s.library_added_at",
    )
    .column_types(ALL_SONGS_COL_TYPES)
    .exec(db)
    .await?;

    let mut tracks = rows
        .into_iter()
        .map(decode_all_songs_row)
        .collect::<anyhow::Result<Vec<_>>>()?;
    sort_tracks(&mut tracks, sort, dir);
    Ok(tracks)
}

#[cfg(test)]
pub async fn playlists_containing_db(
    db: &mut Db,
    song_key: &str,
) -> anyhow::Result<HashSet<String>> {
    let rows = toasty::sql::query(
        "SELECT pe.playlist_id \
         FROM playlist_entries pe \
         INNER JOIN songs s ON s.id = pe.song_id \
         WHERE s.song_key = ?1",
    )
    .bind(song_key)
    .column_types([stmt::Type::String])
    .exec(db)
    .await?;

    rows.into_iter()
        .map(|row| {
            let record = row.into_record();
            col_str(&record.fields, 0, "playlist_id")
        })
        .collect()
}

#[derive(Debug, Clone)]
pub struct PlaylistsSnapshot {
    pub playlists: Vec<PlaylistSummary>,
    pub memberships: HashMap<String, HashSet<String>>,
    pub library_songs: HashSet<String>,
    pub all_songs_count: usize,
}

pub async fn snapshot_db(db: &mut Db) -> anyhow::Result<PlaylistsSnapshot> {
    let playlists = list_playlists_db(db).await?;
    let rows = toasty::sql::query(
        "SELECT s.song_key, pe.playlist_id \
         FROM playlist_entries pe \
         INNER JOIN songs s ON s.id = pe.song_id",
    )
    .column_types([stmt::Type::String, stmt::Type::String])
    .exec(db)
    .await?;

    let mut memberships: HashMap<String, HashSet<String>> = HashMap::new();
    for row in rows {
        let record = row.into_record();
        let song_key = col_str(&record.fields, 0, "song_key")?;
        let playlist_id = col_str(&record.fields, 1, "playlist_id")?;
        memberships.entry(song_key).or_default().insert(playlist_id);
    }

    let lib_rows = toasty::sql::query("SELECT song_key FROM songs WHERE library_added_at IS NOT NULL")
        .column_types([stmt::Type::String])
        .exec(db)
        .await?;
    let mut library_songs = HashSet::new();
    for row in lib_rows {
        let record = row.into_record();
        library_songs.insert(col_str(&record.fields, 0, "song_key")?);
    }

    let mut union_keys: HashSet<&str> = memberships.keys().map(String::as_str).collect();
    for key in &library_songs {
        union_keys.insert(key.as_str());
    }
    let all_songs_count = union_keys.len();

    Ok(PlaylistsSnapshot {
        playlists,
        memberships,
        library_songs,
        all_songs_count,
    })
}

#[derive(Clone, Default)]
pub struct PlaylistsState {
    loaded: bool,
    loading: bool,
    error: Option<String>,
    playlists: Vec<PlaylistSummary>,
    memberships: HashMap<String, HashSet<String>>,
    library_songs: HashSet<String>,
    all_songs_count: usize,
    revision: u64,
}

fn state() -> Signal<PlaylistsState> {
    global::<PlaylistsState>()
}

fn apply_snapshot(snapshot: PlaylistsSnapshot) {
    state().update(|s| {
        s.loaded = true;
        s.loading = false;
        s.error = None;
        s.playlists = snapshot.playlists;
        s.memberships = snapshot.memberships;
        s.library_songs = snapshot.library_songs;
        s.all_songs_count = snapshot.all_songs_count;
        s.revision = s.revision.saturating_add(1);
    });
}

async fn run_db<T, F, Fut>(f: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce(Db) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = anyhow::Result<T>> + Send,
{
    background(async move {
        let db = crate::db::connect().await.map_err(|err| {
            log::error!("database unavailable: {err:#}");
            "Local storage is unavailable.".to_owned()
        })?;
        f(db).await.map_err(|err| err.to_string())
    })
    .await
    .map_err(|_| "Playlist task failed.".to_owned())?
}

/// Loads playlist summaries and memberships into global state once on startup or retry.
pub fn ensure_loaded() {
    let should_start = state().with_untracked(|s| !s.loaded && !s.loading);
    if !should_start {
        return;
    }
    reload();
}

pub fn reload() {
    state().update(|s| {
        s.loading = true;
        s.error = None;
    });
    Owner::detached().run(|| {
        spawn(async move {
            match run_db(|mut db| async move { snapshot_db(&mut db).await }).await {
                Ok(snapshot) => apply_snapshot(snapshot),
                Err(error) => {
                    state().update(|s| {
                        s.loading = false;
                        s.error = Some(error);
                    });
                }
            }
        });
    });
}

pub fn playlists() -> Vec<PlaylistSummary> {
    state().with(|s| s.playlists.clone())
}

pub fn revision() -> u64 {
    state().with(|s| s.revision)
}

pub fn is_loading() -> bool {
    state().with(|s| s.loading)
}

pub fn load_error() -> Option<String> {
    state().with(|s| s.error.clone())
}

pub fn playlists_for_song(song_key: &str) -> HashSet<String> {
    state().with(|s| s.memberships.get(song_key).cloned().unwrap_or_default())
}

pub fn song_playlist_count(song_key: &str) -> usize {
    state().with(|s| s.memberships.get(song_key).map_or(0, HashSet::len))
}

pub fn is_in_library(song_key: &str) -> bool {
    state().with(|s| s.library_songs.contains(song_key))
}

fn spawn_mutation<T, F, Fut>(
    work: F,
    on_done: impl FnOnce(Result<T, String>) + 'static,
) where
    T: Send + 'static,
    F: FnOnce(Db) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = anyhow::Result<T>> + Send,
{
    Owner::detached().run(|| {
        spawn(async move {
            let outcome = run_db(|mut db| async move {
                let value = work(db.clone()).await?;
                let snapshot = snapshot_db(&mut db).await?;
                Ok((value, snapshot))
            })
            .await;

            match outcome {
                Ok((value, snapshot)) => {
                    apply_snapshot(snapshot);
                    on_done(Ok(value));
                }
                Err(error) => on_done(Err(error)),
            }
        });
    });
}

pub fn create_playlist(
    name: String,
    on_done: impl FnOnce(Result<PlaylistSummary, String>) + 'static,
) {
    spawn_mutation(
        move |mut db| async move { create_playlist_db(&mut db, &name, "").await },
        on_done,
    );
}

pub fn create_and_add_songs(
    name: String,
    songs: Vec<SongInput>,
    on_done: impl FnOnce(Result<(PlaylistSummary, BatchAddOutcome), String>) + 'static,
) {
    spawn_mutation(
        move |mut db| async move { create_playlist_and_add_songs_db(&mut db, &name, &songs).await },
        on_done,
    );
}

pub fn reorder_playlists(
    ordered_ids: Vec<String>,
    on_done: impl FnOnce(Result<(), String>) + 'static,
) {
    state().update(|s| {
        let mut by_id: HashMap<String, PlaylistSummary> = s
            .playlists
            .drain(..)
            .map(|p| (p.id.clone(), p))
            .collect();
        for (idx, id) in ordered_ids.iter().enumerate() {
            if let Some(mut pl) = by_id.remove(id) {
                pl.sort_order = idx as i64;
                s.playlists.push(pl);
            }
        }
        let mut remaining: Vec<_> = by_id.into_values().collect();
        remaining.sort_by(|a, b| a.sort_order.cmp(&b.sort_order).then_with(|| a.id.cmp(&b.id)));
        s.playlists.extend(remaining);
    });
    spawn_mutation(
        move |mut db| async move { reorder_playlists_db(&mut db, &ordered_ids).await },
        move |res| {
            if res.is_err() {
                reload();
            }
            on_done(res);
        },
    );
}

pub fn toggle_song_in_library(song: SongInput, on_done: impl FnOnce(Result<bool, String>) + 'static) {
    spawn_mutation(
        move |mut db| async move { toggle_song_in_library_db(&mut db, &song).await },
        on_done,
    );
}

pub fn add_songs_to_library(
    songs: Vec<SongInput>,
    on_done: impl FnOnce(Result<BatchAddOutcome, String>) + 'static,
) {
    spawn_mutation(
        move |mut db| async move { add_songs_to_library_db(&mut db, &songs).await },
        on_done,
    );
}

pub fn add_songs_to_playlist(
    playlist_id: String,
    songs: Vec<SongInput>,
    on_done: impl FnOnce(Result<BatchAddOutcome, String>) + 'static,
) {
    spawn_mutation(
        move |mut db| async move { add_songs_to_playlist_db(&mut db, &playlist_id, &songs).await },
        on_done,
    );
}

pub fn remove_song_from_all(song_id: String, on_done: impl FnOnce(Result<(), String>) + 'static) {
    spawn_mutation(
        move |mut db| async move { remove_song_from_all_db(&mut db, &song_id).await },
        on_done,
    );
}

fn format_batch_toast(verb_target: &str, album_title: &str, outcome: BatchAddOutcome) -> String {
    let total = outcome.added + outcome.already_present;
    if outcome.added == 0 {
        if total == 0 {
            format!("No tracks found for “{album_title}”.")
        } else if total == 1 {
            format!("Track already in {verb_target}")
        } else {
            format!("All {total} tracks already in {verb_target}")
        }
    } else if outcome.added == 1 {
        format!("Added 1 track to {verb_target}")
    } else {
        format!("Added {} tracks to {verb_target}", outcome.added)
    }
}

pub fn add_release_group_to_playlist(
    playlist_id: String,
    playlist_name: String,
    rg_id: String,
    album_title: String,
) {
    let toast_id = crate::ui::toast::show_loading(format!("Adding “{album_title}” to {playlist_name}…"));
    Owner::detached().run(|| {
        spawn(async move {
            match catalog::release(rg_id, true).await {
                Ok(resp) => {
                    let songs = SongInput::from_release(&resp.release, &resp.release_group);
                    if songs.is_empty() {
                        crate::ui::toast::finish_error(
                            toast_id,
                            format!("No tracks found for “{album_title}”."),
                        );
                        return;
                    }
                    add_songs_to_playlist(playlist_id, songs, move |res| match res {
                        Ok(outcome) => {
                            let msg = format_batch_toast(&playlist_name, &album_title, outcome);
                            crate::ui::toast::finish_success(toast_id, msg);
                        }
                        Err(err) => crate::ui::toast::finish_error(toast_id, err),
                    });
                }
                Err(err) => crate::ui::toast::finish_error(toast_id, err),
            }
        });
    });
}

pub fn add_release_group_to_library(rg_id: String, album_title: String) {
    let toast_id = crate::ui::toast::show_loading(format!("Saving “{album_title}” to All songs…"));
    Owner::detached().run(|| {
        spawn(async move {
            match catalog::release(rg_id, true).await {
                Ok(resp) => {
                    let songs = SongInput::from_release(&resp.release, &resp.release_group);
                    if songs.is_empty() {
                        crate::ui::toast::finish_error(
                            toast_id,
                            format!("No tracks found for “{album_title}”."),
                        );
                        return;
                    }
                    add_songs_to_library(songs, move |res| match res {
                        Ok(outcome) => {
                            let msg = format_batch_toast("All songs", &album_title, outcome);
                            crate::ui::toast::finish_success(toast_id, msg);
                        }
                        Err(err) => crate::ui::toast::finish_error(toast_id, err),
                    });
                }
                Err(err) => crate::ui::toast::finish_error(toast_id, err),
            }
        });
    });
}

pub fn create_playlist_and_add_release_group(
    name: String,
    rg_id: String,
    album_title: String,
    on_done: impl FnOnce(Result<PlaylistSummary, String>) + 'static,
) {
    let toast_id = crate::ui::toast::show_loading(format!("Adding “{album_title}” to {name}…"));
    Owner::detached().run(|| {
        spawn(async move {
            match catalog::release(rg_id, true).await {
                Ok(resp) => {
                    let songs = SongInput::from_release(&resp.release, &resp.release_group);
                    create_and_add_songs(name.clone(), songs, move |res| match res {
                        Ok((summary, outcome)) => {
                            let msg = format_batch_toast(&summary.name, &album_title, outcome);
                            crate::ui::toast::finish_success(toast_id, msg);
                            on_done(Ok(summary));
                        }
                        Err(err) => {
                            crate::ui::toast::finish_error(toast_id, err.clone());
                            on_done(Err(err));
                        }
                    });
                }
                Err(err) => {
                    crate::ui::toast::finish_error(toast_id, err.clone());
                    on_done(Err(err));
                }
            }
        });
    });
}

pub fn rename_playlist(
    playlist_id: String,
    new_name: String,
    on_done: impl FnOnce(Result<(), String>) + 'static,
) {
    spawn_mutation(
        move |mut db| async move { rename_playlist_db(&mut db, &playlist_id, &new_name).await },
        on_done,
    );
}

pub fn delete_playlist(playlist_id: String, on_done: impl FnOnce(Result<(), String>) + 'static) {
    spawn_mutation(
        move |mut db| async move { delete_playlist_db(&mut db, &playlist_id).await },
        on_done,
    );
}

pub fn remove_song(
    playlist_id: String,
    song_id: String,
    on_done: impl FnOnce(Result<(), String>) + 'static,
) {
    spawn_mutation(
        move |mut db| async move { remove_entry_db(&mut db, &playlist_id, &song_id).await },
        on_done,
    );
}

pub fn toggle_song(
    playlist_id: String,
    song: SongInput,
    on_done: impl FnOnce(Result<bool, String>) + 'static,
) {
    spawn_mutation(
        move |mut db| async move { toggle_song_db(&mut db, &playlist_id, &song).await },
        on_done,
    );
}

pub async fn load_playlist_tracks(
    playlist_id: String,
    sort: SortField,
    dir: SortDir,
) -> Result<Option<(PlaylistSummary, Vec<PlaylistTrack>)>, String> {
    run_db(move |mut db| async move { playlist_tracks_db(&mut db, &playlist_id, sort, dir).await })
        .await
}

pub async fn load_all_songs(sort: SortField, dir: SortDir) -> Result<Vec<PlaylistTrack>, String> {
    run_db(move |mut db| async move { all_songs_db(&mut db, sort, dir).await }).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::tests::test_memory_db;

    fn song(key: &str, title: &str, artist: &str) -> SongInput {
        SongInput {
            song_key: format!("mb:{key}"),
            recording_id: Some(key.to_owned()),
            title: title.to_owned(),
            artist: artist.to_owned(),
            album_artist: None,
            album: None,
            track_number: None,
            disc_number: None,
            release_date: None,
            length_ms: Some(180_000),
            release_id: None,
            release_group_id: None,
            cover_art_url: None,
        }
    }

    fn track(id: &str, title: &str, artist: &str, added_at: i64) -> PlaylistTrack {
        PlaylistTrack {
            song_id: id.to_owned(),
            song_key: format!("mb:{id}"),
            recording_id: Some(id.to_owned()),
            title: title.to_owned(),
            artist: artist.to_owned(),
            album_artist: None,
            album: None,
            track_number: None,
            disc_number: None,
            release_date: None,
            length_ms: None,
            release_id: None,
            release_group_id: None,
            cover_art_url: None,
            added_at,
        }
    }

    #[test]
    fn sort_tracks_handles_all_fields_directions_and_missing_values() {
        let mut a = track("s1", "beta", "Zed", 300);
        a.album = Some("Alpha Album".into());
        a.disc_number = Some(1);
        a.track_number = Some(10);
        a.release_date = Some("2020-05-01".into());

        let mut b = track("s2", "Alpha", "amy", 100);
        b.album = Some("zeta Album".into());
        b.disc_number = Some(2);
        b.track_number = Some(1);
        b.release_date = Some("2018-01-01".into());

        let c = track("s3", "Gamma", "Bob", 200);
        // Optional fields left None; should always sort last for Album/Track/Date.

        let mut list = vec![a.clone(), b.clone(), c.clone()];

        sort_tracks(&mut list, SortField::Added, SortDir::Asc);
        assert_eq!(ids(&list), vec!["s2", "s3", "s1"]);
        sort_tracks(&mut list, SortField::Added, SortDir::Desc);
        assert_eq!(ids(&list), vec!["s1", "s3", "s2"]);

        sort_tracks(&mut list, SortField::Title, SortDir::Asc);
        assert_eq!(ids(&list), vec!["s2", "s1", "s3"]);
        sort_tracks(&mut list, SortField::Title, SortDir::Desc);
        assert_eq!(ids(&list), vec!["s3", "s1", "s2"]);

        sort_tracks(&mut list, SortField::Artist, SortDir::Asc);
        assert_eq!(ids(&list), vec!["s2", "s3", "s1"]);
        sort_tracks(&mut list, SortField::Artist, SortDir::Desc);
        assert_eq!(ids(&list), vec!["s1", "s3", "s2"]);

        sort_tracks(&mut list, SortField::Album, SortDir::Asc);
        assert_eq!(ids(&list), vec!["s1", "s2", "s3"]);
        sort_tracks(&mut list, SortField::Album, SortDir::Desc);
        assert_eq!(ids(&list), vec!["s2", "s1", "s3"]);

        sort_tracks(&mut list, SortField::Track, SortDir::Asc);
        assert_eq!(ids(&list), vec!["s1", "s2", "s3"]);
        sort_tracks(&mut list, SortField::Track, SortDir::Desc);
        assert_eq!(ids(&list), vec!["s2", "s1", "s3"]);

        sort_tracks(&mut list, SortField::Date, SortDir::Asc);
        assert_eq!(ids(&list), vec!["s2", "s1", "s3"]);
        sort_tracks(&mut list, SortField::Date, SortDir::Desc);
        assert_eq!(ids(&list), vec!["s1", "s2", "s3"]);
    }

    fn ids(list: &[PlaylistTrack]) -> Vec<&str> {
        list.iter().map(|t| t.song_id.as_str()).collect()
    }

    #[tokio::test]
    async fn playlist_crud_validates_names_and_lists_counts() {
        let mut db = test_memory_db().await;

        assert!(create_playlist_db(&mut db, "   ", "").await.is_err());
        let p1 = create_playlist_db(&mut db, "  Favorites ", "")
            .await
            .unwrap();
        assert_eq!(p1.name, "Favorites");

        assert!(rename_playlist_db(&mut db, &p1.id, "  ").await.is_err());
        rename_playlist_db(&mut db, &p1.id, "Late Night")
            .await
            .unwrap();

        let list = list_playlists_db(&mut db).await.unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].name, "Late Night");
        assert_eq!(list[0].song_count, 0);
    }

    #[tokio::test]
    async fn add_dedupes_within_playlist_and_shares_song_across_playlists() {
        let mut db = test_memory_db().await;
        let p1 = create_playlist_db(&mut db, "One", "").await.unwrap();
        let p2 = create_playlist_db(&mut db, "Two", "").await.unwrap();
        let rec = song("rec-1", "Creep", "Radiohead");

        assert_eq!(
            add_song_db(&mut db, &p1.id, &rec).await.unwrap(),
            AddOutcome::Added
        );
        assert_eq!(
            add_song_db(&mut db, &p1.id, &rec).await.unwrap(),
            AddOutcome::AlreadyPresent
        );
        assert_eq!(
            add_song_db(&mut db, &p2.id, &rec).await.unwrap(),
            AddOutcome::Added
        );

        let containing = playlists_containing_db(&mut db, &rec.song_key).await.unwrap();
        assert_eq!(containing, HashSet::from([p1.id.clone(), p2.id.clone()]));

        // Only one Song row should exist for rec-1.
        let song_rows = toasty::sql::query("SELECT COUNT(*) FROM songs")
            .column_types([stmt::Type::I64])
            .exec(&mut db)
            .await
            .unwrap();
        let count = col_i64(&song_rows[0].as_record_unwrap().fields, 0, "count").unwrap();
        assert_eq!(count, 1);
    }

    #[tokio::test]
    async fn all_songs_dedupes_with_earliest_added_at_and_delete_preserves_song() {
        let mut db = test_memory_db().await;
        let p1 = create_playlist_db(&mut db, "First", "").await.unwrap();
        let p2 = create_playlist_db(&mut db, "Second", "").await.unwrap();
        let r1 = song("rec-1", "Track A", "Artist A");
        let r2 = song("rec-2", "Track B", "Artist B");

        add_song_db(&mut db, &p1.id, &r1).await.unwrap();
        add_song_db(&mut db, &p2.id, &r1).await.unwrap();
        add_song_db(&mut db, &p2.id, &r2).await.unwrap();

        // Give p1's entry an explicitly earlier added_at and p2's an explicitly later added_at.
        toasty::sql::statement(
            "UPDATE playlist_entries SET added_at = 100 WHERE playlist_id = ?1",
        )
        .bind(p1.id.as_str())
        .exec(&mut db)
        .await
        .unwrap();
        toasty::sql::statement(
            "UPDATE playlist_entries SET added_at = 500 WHERE playlist_id = ?1",
        )
        .bind(p2.id.as_str())
        .exec(&mut db)
        .await
        .unwrap();

        let all = all_songs_db(&mut db, SortField::Added, SortDir::Asc)
            .await
            .unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].song_key, "mb:rec-1");
        assert_eq!(all[0].added_at, 100);
        assert_eq!(all[1].song_key, "mb:rec-2");
        assert_eq!(all[1].added_at, 500);

        // Remove r2 from p2 and delete p1.
        remove_entry_db(&mut db, &p2.id, &all[1].song_id)
            .await
            .unwrap();
        delete_playlist_db(&mut db, &p1.id).await.unwrap();

        let all_after = all_songs_db(&mut db, SortField::Added, SortDir::Asc)
            .await
            .unwrap();
        assert_eq!(all_after.len(), 1);
        assert_eq!(all_after[0].song_key, "mb:rec-1");
        assert_eq!(all_after[0].added_at, 500);

        // Song rows are preserved even after entries are removed / playlists deleted.
        let song_rows = toasty::sql::query("SELECT COUNT(*) FROM songs")
            .column_types([stmt::Type::I64])
            .exec(&mut db)
            .await
            .unwrap();
        let count = col_i64(&song_rows[0].as_record_unwrap().fields, 0, "count").unwrap();
        assert_eq!(count, 2);
    }

    #[test]
    fn format_unix_date_formats_utc_calendar_dates() {
        assert_eq!(format_unix_date(0), "—");
        assert_eq!(format_unix_date(1_700_000_000), "2023-11-14");
    }

    #[test]
    fn sort_tracks_breaks_added_ties_by_album_disc_and_track() {
        let mut t1 = track("s1", "Z Track", "Artist", 500);
        t1.album = Some("Alpha".into());
        t1.disc_number = Some(1);
        t1.track_number = Some(2);

        let mut t2 = track("s2", "A Track", "Artist", 500);
        t2.album = Some("Alpha".into());
        t2.disc_number = Some(1);
        t2.track_number = Some(1);

        let mut t3 = track("s3", "M Track", "Artist", 500);
        t3.album = Some("Alpha".into());
        t3.disc_number = Some(2);
        t3.track_number = Some(1);

        let mut list = vec![t3, t1, t2];
        sort_tracks(&mut list, SortField::Added, SortDir::Asc);
        assert_eq!(ids(&list), vec!["s2", "s1", "s3"]);
    }

    #[test]
    fn reorder_helpers_handle_valid_and_noop_moves() {
        let ids = vec!["a".into(), "b".into(), "c".into()];
        assert_eq!(
            reorder_ids(&ids, "c", 0),
            Some(vec!["c".into(), "a".into(), "b".into()])
        );
        assert_eq!(reorder_ids(&ids, "a", 0), None);
        assert_eq!(reorder_ids(&ids, "missing", 1), None);

        assert_eq!(move_to_slot(&ids, "a", 0), None);
        assert_eq!(move_to_slot(&ids, "a", 1), None);
        assert_eq!(
            move_to_slot(&ids, "a", 3),
            Some(vec!["b".into(), "c".into(), "a".into()])
        );
        assert_eq!(
            move_to_slot(&ids, "c", 1),
            Some(vec!["a".into(), "c".into(), "b".into()])
        );

        assert_eq!(move_playlist_by(&ids, "a", -1), None);
        assert_eq!(move_playlist_by(&ids, "c", 1), None);
        assert_eq!(
            move_playlist_by(&ids, "a", 1),
            Some(vec!["b".into(), "a".into(), "c".into()])
        );
        assert_eq!(
            move_playlist_by(&ids, "c", -1),
            Some(vec!["a".into(), "c".into(), "b".into()])
        );
    }

    #[tokio::test]
    async fn playlists_append_at_bottom_and_reorder_persists() {
        let mut db = test_memory_db().await;
        let p1 = create_playlist_db(&mut db, "First", "").await.unwrap();
        let p2 = create_playlist_db(&mut db, "Second", "").await.unwrap();
        let p3 = create_playlist_db(&mut db, "Third", "").await.unwrap();

        assert_eq!((p1.sort_order, p2.sort_order, p3.sort_order), (0, 1, 2));
        let listed = list_playlists_db(&mut db).await.unwrap();
        assert_eq!(
            listed.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(),
            vec![p1.id.as_str(), p2.id.as_str(), p3.id.as_str()]
        );

        reorder_playlists_db(&mut db, &[p3.id.clone(), p1.id.clone(), p2.id.as_str().to_owned()])
            .await
            .unwrap();
        let reordered = list_playlists_db(&mut db).await.unwrap();
        assert_eq!(
            reordered.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(),
            vec![p3.id.as_str(), p1.id.as_str(), p2.id.as_str()]
        );
    }

    #[tokio::test]
    async fn standalone_all_songs_union_and_removal_semantics() {
        let mut db = test_memory_db().await;
        let p1 = create_playlist_db(&mut db, "Favs", "").await.unwrap();
        let s_lib = song("lib-only", "Standalone", "Artist A");
        let s_both = song("both", "Both", "Artist B");
        let s_pl = song("pl-only", "Playlist Only", "Artist C");

        assert!(toggle_song_in_library_db(&mut db, &s_lib).await.unwrap());
        assert!(toggle_song_in_library_db(&mut db, &s_both).await.unwrap());
        add_song_db(&mut db, &p1.id, &s_both).await.unwrap();
        add_song_db(&mut db, &p1.id, &s_pl).await.unwrap();

        let snap = snapshot_db(&mut db).await.unwrap();
        assert_eq!(snap.all_songs_count, 3);
        assert!(snap.library_songs.contains(&s_lib.song_key));
        assert!(snap.library_songs.contains(&s_both.song_key));
        assert!(!snap.library_songs.contains(&s_pl.song_key));

        let all = all_songs_db(&mut db, SortField::Title, SortDir::Asc)
            .await
            .unwrap();
        assert_eq!(all.len(), 3);

        // Removing s_both from p1 keeps it in All songs because library_added_at is set.
        let both_id = all
            .iter()
            .find(|t| t.song_key == s_both.song_key)
            .unwrap()
            .song_id
            .clone();
        let pl_only_id = all
            .iter()
            .find(|t| t.song_key == s_pl.song_key)
            .unwrap()
            .song_id
            .clone();
        remove_entry_db(&mut db, &p1.id, &both_id).await.unwrap();

        let after_pl_remove = all_songs_db(&mut db, SortField::Title, SortDir::Asc)
            .await
            .unwrap();
        assert!(after_pl_remove.iter().any(|t| t.song_key == s_both.song_key));

        // Re-add s_both to p1, then remove_song_from_all drops it from both library and playlists.
        add_song_db(&mut db, &p1.id, &s_both).await.unwrap();
        remove_song_from_all_db(&mut db, &both_id).await.unwrap();
        // Removing s_pl from p1 drops it from All songs because library_added_at is NULL.
        remove_entry_db(&mut db, &p1.id, &pl_only_id).await.unwrap();

        let snap_after = snapshot_db(&mut db).await.unwrap();
        assert_eq!(snap_after.all_songs_count, 1);
        let final_all = all_songs_db(&mut db, SortField::Title, SortDir::Asc)
            .await
            .unwrap();
        assert_eq!(final_all.len(), 1);
        assert_eq!(final_all[0].song_key, s_lib.song_key);
    }

    #[tokio::test]
    async fn batch_add_to_playlist_library_and_create_are_idempotent() {
        let mut db = test_memory_db().await;
        let s1 = song("t1", "Track 1", "Artist");
        let s2 = song("t2", "Track 2", "Artist");
        let s3 = song("t3", "Track 3", "Artist");

        let (pl, created_outcome) =
            create_playlist_and_add_songs_db(&mut db, "Album Run", &[s1.clone(), s2.clone()])
                .await
                .unwrap();
        assert_eq!(pl.song_count, 2);
        assert_eq!(
            created_outcome,
            BatchAddOutcome {
                added: 2,
                already_present: 0
            }
        );

        let second_outcome =
            add_songs_to_playlist_db(&mut db, &pl.id, &[s2.clone(), s3.clone()])
                .await
                .unwrap();
        assert_eq!(
            second_outcome,
            BatchAddOutcome {
                added: 1,
                already_present: 1
            }
        );

        let lib_first = add_songs_to_library_db(&mut db, &[s1.clone(), s2.clone()])
            .await
            .unwrap();
        assert_eq!(
            lib_first,
            BatchAddOutcome {
                added: 2,
                already_present: 0
            }
        );
        let lib_second = add_songs_to_library_db(&mut db, &[s2, s3]).await.unwrap();
        assert_eq!(
            lib_second,
            BatchAddOutcome {
                added: 1,
                already_present: 1
            }
        );
    }
}
