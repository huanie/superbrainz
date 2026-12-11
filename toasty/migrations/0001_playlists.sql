CREATE TABLE IF NOT EXISTS "playlists" (
    "id" TEXT NOT NULL,
    "name" TEXT NOT NULL,
    "description" TEXT NOT NULL,
    "created_at" BIGINT NOT NULL,
    "updated_at" BIGINT NOT NULL,
    "sort_order" BIGINT NOT NULL DEFAULT 0,
    PRIMARY KEY ("id")
);
-- #[toasty::breakpoint]
CREATE TABLE IF NOT EXISTS "songs" (
    "id" TEXT NOT NULL,
    "song_key" TEXT NOT NULL,
    "recording_id" TEXT,
    "title" TEXT NOT NULL,
    "artist" TEXT NOT NULL,
    "album_artist" TEXT,
    "album" TEXT,
    "track_number" BIGINT,
    "disc_number" BIGINT,
    "release_date" TEXT,
    "length_ms" BIGINT,
    "release_id" TEXT,
    "release_group_id" TEXT,
    "cover_art_url" TEXT,
    "updated_at" BIGINT NOT NULL,
    "library_added_at" BIGINT,
    PRIMARY KEY ("id")
);
-- #[toasty::breakpoint]
CREATE UNIQUE INDEX IF NOT EXISTS "idx_songs_song_key"
    ON "songs" ("song_key");
-- #[toasty::breakpoint]
CREATE TABLE IF NOT EXISTS "playlist_entries" (
    "id" TEXT NOT NULL,
    "playlist_id" TEXT NOT NULL,
    "song_id" TEXT NOT NULL,
    "added_at" BIGINT NOT NULL,
    PRIMARY KEY ("id")
);
-- #[toasty::breakpoint]
CREATE UNIQUE INDEX IF NOT EXISTS "idx_playlist_entries_playlist_song"
    ON "playlist_entries" ("playlist_id", "song_id");
-- #[toasty::breakpoint]
CREATE INDEX IF NOT EXISTS "idx_playlist_entries_song_id"
    ON "playlist_entries" ("song_id");
