//! Genre choices for the search filter's autocomplete.
//!
//! MusicBrainz has no genre *search* endpoint (`/ws/2/genre?query=` answers
//! 503), only the paginated `/ws/2/genre/all`, which returns 100 names per
//! request. `genres.txt` is a snapshot of its 2,227 names, one per line,
//! sorted case-insensitively. Refresh it by re-running the paginated fetch;
//! the list changes a few times a year at most.

/// One genre name per line, as the autocomplete route serves them.
const GENRES: &str = include_str!("genres.txt");

/// Every genre name, newline-separated.
pub fn names() -> &'static str {
    GENRES
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_snapshot_is_a_sorted_list_of_names() {
        let names: Vec<_> = names().lines().collect();
        assert!(names.len() > 2000);
        assert!(
            names
                .iter()
                .all(|name| *name == name.trim() && !name.is_empty())
        );
        assert!(names.contains(&"rock"));
        assert!(names.contains(&"jazz"));
        let mut sorted = names.clone();
        sorted.sort_by_key(|name| name.to_lowercase());
        assert_eq!(names, sorted);
    }
}
