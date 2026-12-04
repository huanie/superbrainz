CREATE TABLE IF NOT EXISTS "cache_entries" (
    "key" TEXT NOT NULL,
    "payload" TEXT NOT NULL,
    "fetched_at" BIGINT NOT NULL,
    PRIMARY KEY ("key")
);
