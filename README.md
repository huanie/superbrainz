# SuperBrainz

A Rust-only Native Shell app for read-only MusicBrainz browsing. It uses
`musicbrainz_rs` for typed API calls and SQLite for cached responses.

```sh
nsh check
nsh test
nsh run
```

`cargo run` starts the desktop app directly. Cache data lives in the app's
platform data directory; MusicBrainz remains canonical.

The native slice includes search, artist and release/release-group details,
playlists and virtual All songs, charts placeholder, sidebar navigation, and an
inert player dock. Charts placeholder and playback are not implemented.

## Disclaimer

SuperBrainz is an independent, unofficial project and is not affiliated with,
endorsed by, or sponsored by the MetaBrainz Foundation, MusicBrainz,
CritiqueBrainz, or ListenBrainz. All related names and trademarks belong to
their respective owners.
