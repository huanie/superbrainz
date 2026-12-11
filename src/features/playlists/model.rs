#[derive(Debug, Clone, toasty::Model)]
pub struct Playlist {
    #[key]
    pub id: String,
    pub name: String,
    pub description: String,
    pub created_at: i64,
    pub updated_at: i64,
    pub sort_order: i64,
}

#[derive(Debug, Clone, toasty::Model)]
pub struct Song {
    #[key]
    pub id: String,
    #[unique]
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
    pub updated_at: i64,
    pub library_added_at: Option<i64>,
}

#[derive(Debug, Clone, toasty::Model)]
#[unique(playlist_id, song_id)]
pub struct PlaylistEntry {
    #[key]
    pub id: String,
    pub playlist_id: String,
    #[index]
    pub song_id: String,
    pub added_at: i64,
}

/// Generates a random RFC 4122 v4 UUID string.
pub(crate) fn new_uuid() -> anyhow::Result<String> {
    let mut bytes = [0_u8; 16];
    getrandom::fill(&mut bytes)
        .map_err(|err| anyhow::anyhow!("random UUID generation failed: {err}"))?;
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Ok(format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        bytes[0],
        bytes[1],
        bytes[2],
        bytes[3],
        bytes[4],
        bytes[5],
        bytes[6],
        bytes[7],
        bytes[8],
        bytes[9],
        bytes[10],
        bytes[11],
        bytes[12],
        bytes[13],
        bytes[14],
        bytes[15],
    ))
}
