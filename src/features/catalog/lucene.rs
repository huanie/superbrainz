//! Compiles a search request into MusicBrainz Lucene query syntax.

use super::types::SearchRequest;

/// A MusicBrainz search index. Each index exposes different field names, so
/// the same request compiles to a different query per index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Index {
    Artist,
    Recording,
    ReleaseGroup,
}

impl Index {
    fn field_for(self, filter: &str) -> Option<&'static str> {
        use Index::*;
        match (self, filter) {
            (_, "artist") => Some("artist"),
            (Recording, "release") => Some("release"),
            (ReleaseGroup, "release") => Some("releasegroup"),
            (Recording, "recording") => Some("recording"),
            (Recording | ReleaseGroup, "type") => Some("primarytype"),
            (Recording | ReleaseGroup, "status") => Some("status"),
            (Artist | Recording, "country") => Some("country"),
            (Recording, "isrc") => Some("isrc"),
            (_, "tag") => Some("tag"),
            _ => None,
        }
    }

    fn date_field(self) -> Option<&'static str> {
        match self {
            Index::Artist => None,
            Index::Recording => Some("date"),
            Index::ReleaseGroup => Some("firstreleasedate"),
        }
    }
}

/// Reason a search request could not compile for an index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompileError {
    Empty,
    InvalidDate(String),
}

impl CompileError {
    pub fn into_message(self) -> String {
        match self {
            Self::Empty => "search query is empty".to_owned(),
            Self::InvalidDate(msg) => msg,
        }
    }
}

/// Compiles `req` for one index. Returns `Err` when the request would produce
/// an invalid or empty query for that index.
pub fn compile(index: Index, req: &SearchRequest) -> Result<String, CompileError> {
    let mut query = String::new();

    if let Some(q) = req
        .query
        .as_deref()
        .map(str::trim)
        .filter(|q| !q.is_empty())
    {
        push_term(&mut query, |out| escape_free_text_into(out, q));
    }

    if let Some(f) = &req.filters {
        // Dates reach Lucene as bare range syntax, so they must be validated
        // rather than escaped.
        if let Some(d) = &f.date {
            for v in [&d.from, &d.to].into_iter().flatten() {
                if v.is_empty() {
                    continue;
                }
                if !valid_date(v) {
                    return Err(CompileError::InvalidDate(format!(
                        "invalid date filter {v:?}; expected YYYY, YYYY-MM or YYYY-MM-DD"
                    )));
                }
            }
        }

        let simple: [(&str, Option<&String>); 8] = [
            ("artist", f.artist.as_ref()),
            ("release", f.release.as_ref()),
            ("recording", f.recording.as_ref()),
            ("type", f.r#type.as_ref()),
            ("status", f.status.as_ref()),
            ("country", f.country.as_ref()),
            ("isrc", f.isrc.as_ref()),
            ("tag", f.tag.as_ref()),
        ];
        for (name, value) in simple {
            let Some(value) = value else { continue };
            if value.trim().is_empty() {
                continue;
            }
            if let Some(field) = index.field_for(name) {
                push_term(&mut query, |out| {
                    out.push_str(field);
                    out.push_str(":\"");
                    escape_into(out, value);
                    out.push('"');
                });
            }
        }

        if let Some(d) = &f.date
            && let Some(field) = index.date_field()
        {
            let from = d.from.as_deref().filter(|v| !v.is_empty());
            let to = d.to.as_deref().filter(|v| !v.is_empty());
            match (from, to) {
                (Some(from), Some(to)) => push_term(&mut query, |out| {
                    out.push_str(field);
                    out.push_str(":[");
                    out.push_str(from);
                    out.push_str(" TO ");
                    out.push_str(to);
                    out.push(']');
                }),
                (Some(from), None) => push_term(&mut query, |out| {
                    out.push_str(field);
                    out.push_str(":[");
                    out.push_str(from);
                    out.push_str(" TO *]");
                }),
                (None, Some(to)) => push_term(&mut query, |out| {
                    out.push_str(field);
                    out.push_str(":[* TO ");
                    out.push_str(to);
                    out.push(']');
                }),
                (None, None) => {}
            }
        }
    }

    if query.is_empty() {
        return Err(CompileError::Empty);
    }
    Ok(query)
}

fn push_term(out: &mut String, write: impl FnOnce(&mut String)) {
    if !out.is_empty() {
        out.push_str(" AND ");
    }
    write(out);
}

fn escape_free_text_into(out: &mut String, s: &str) {
    let mut rest = s;
    while !rest.is_empty() {
        let ws_len = rest.find(|c: char| !c.is_whitespace()).unwrap_or(rest.len());
        if ws_len > 0 {
            out.push_str(&rest[..ws_len]);
            rest = &rest[ws_len..];
            continue;
        }
        let word_len = rest.find(char::is_whitespace).unwrap_or(rest.len());
        let word = &rest[..word_len];
        match word {
            "AND" => out.push_str("and"),
            "OR" => out.push_str("or"),
            "NOT" => out.push_str("not"),
            _ => escape_into(out, word),
        }
        rest = &rest[word_len..];
    }
}

fn escape_into(out: &mut String, s: &str) {
    for c in s.chars() {
        if matches!(
            c,
            '\\' | '+'
                | '-'
                | '!'
                | '('
                | ')'
                | ':'
                | '^'
                | '['
                | ']'
                | '"'
                | '{'
                | '}'
                | '~'
                | '*'
                | '?'
                | '|'
                | '&'
                | '/'
        ) {
            out.push('\\');
        }
        out.push(c);
    }
}

/// Shape check for YYYY, YYYY-MM or YYYY-MM-DD. Digits and dashes only, so a
/// validated date can be spliced into Lucene range syntax unescaped.
fn valid_date(v: &str) -> bool {
    let mut parts = v.split('-');
    let year = parts.next().unwrap_or_default();
    let month = parts.next();
    let day = parts.next();
    year.len() == 4
        && year.bytes().all(|b| b.is_ascii_digit())
        && month.is_none_or(|m| m.len() == 2 && m.bytes().all(|b| b.is_ascii_digit()))
        && day.is_none_or(|d| d.len() == 2 && d.bytes().all(|b| b.is_ascii_digit()))
        && parts.next().is_none()
}

#[cfg(test)]
mod tests {
    use super::super::types::{DateFilter, Filters};
    use super::*;

    fn req(query: Option<&str>, filters: Filters) -> SearchRequest {
        SearchRequest {
            query: query.map(String::from),
            filters: Some(filters),
            ..Default::default()
        }
    }

    fn date(from: Option<&str>, to: Option<&str>) -> Filters {
        Filters {
            date: Some(DateFilter {
                from: from.map(String::from),
                to: to.map(String::from),
            }),
            ..Default::default()
        }
    }

    #[test]
    fn date_ranges() {
        assert_eq!(
            compile(Index::Recording, &req(None, date(Some("1995-01-01"), None))).unwrap(),
            "date:[1995-01-01 TO *]"
        );
        assert_eq!(
            compile(Index::Recording, &req(None, date(None, Some("2005-12-31")))).unwrap(),
            "date:[* TO 2005-12-31]"
        );
        assert_eq!(
            compile(
                Index::Recording,
                &req(None, date(Some("1995-01-01"), Some("2005-12-31")))
            )
            .unwrap(),
            "date:[1995-01-01 TO 2005-12-31]"
        );
    }

    #[test]
    fn date_field_per_index() {
        assert_eq!(
            compile(
                Index::ReleaseGroup,
                &req(None, date(Some("2001"), Some("2001")))
            )
            .unwrap(),
            "firstreleasedate:[2001 TO 2001]"
        );
        assert_eq!(
            compile(Index::Recording, &req(None, date(Some("2001"), Some("2001")))).unwrap(),
            "date:[2001 TO 2001]"
        );
        assert_eq!(
            compile(Index::Artist, &req(None, date(Some("2001"), None))),
            Err(CompileError::Empty)
        );
    }

    #[test]
    fn invalid_date_rejected() {
        let err = compile(Index::Recording, &req(None, date(Some("2001/01"), None))).unwrap_err();
        assert!(matches!(err, CompileError::InvalidDate(msg) if msg.contains("invalid date filter")));
    }

    #[test]
    fn free_text_is_escaped_unquoted() {
        assert_eq!(
            compile(
                Index::Recording,
                &req(Some("a+b:c (live)"), Filters::default())
            )
            .unwrap(),
            "a\\+b\\:c \\(live\\)"
        );
    }

    #[test]
    fn filter_values_are_quoted_and_escaped() {
        let f = Filters {
            artist: Some("foo\"bar".into()),
            ..Default::default()
        };
        assert_eq!(
            compile(Index::Recording, &req(None, f)).unwrap(),
            "artist:\"foo\\\"bar\""
        );
    }

    #[test]
    fn field_mapping_per_index() {
        let f = Filters {
            isrc: Some("GBDUW0300001".into()),
            ..Default::default()
        };
        assert_eq!(
            compile(Index::Recording, &req(Some("song"), f.clone())).unwrap(),
            "song AND isrc:\"GBDUW0300001\""
        );
        assert_eq!(
            compile(Index::ReleaseGroup, &req(Some("song"), f)).unwrap(),
            "song"
        );

        let f = Filters {
            r#type: Some("album".into()),
            ..Default::default()
        };
        assert_eq!(
            compile(Index::ReleaseGroup, &req(None, f.clone())).unwrap(),
            "primarytype:\"album\""
        );
        assert!(compile(Index::Artist, &req(None, f)).is_err());

        let f = Filters {
            country: Some("FR".into()),
            ..Default::default()
        };
        assert_eq!(
            compile(Index::Artist, &req(None, f.clone())).unwrap(),
            "country:\"FR\""
        );
        assert!(compile(Index::ReleaseGroup, &req(None, f)).is_err());
    }

    #[test]
    fn release_filter_maps_to_each_index_title_field() {
        let f = Filters {
            release: Some("Discovery".into()),
            ..Default::default()
        };
        assert_eq!(
            compile(Index::ReleaseGroup, &req(None, f.clone())).unwrap(),
            "releasegroup:\"Discovery\""
        );
        assert_eq!(
            compile(Index::Recording, &req(None, f.clone())).unwrap(),
            "release:\"Discovery\""
        );
        assert!(compile(Index::Artist, &req(None, f)).is_err());
    }

    #[test]
    fn recording_filter_only_on_recording_index() {
        let f = Filters {
            recording: Some("One More Time".into()),
            ..Default::default()
        };
        assert_eq!(
            compile(Index::Recording, &req(None, f.clone())).unwrap(),
            "recording:\"One More Time\""
        );
        assert!(compile(Index::ReleaseGroup, &req(None, f)).is_err());
    }

    #[test]
    fn tag_applies_to_every_index() {
        for index in [Index::Artist, Index::Recording, Index::ReleaseGroup] {
            let f = Filters {
                tag: Some("electronic".into()),
                ..Default::default()
            };
            assert_eq!(compile(index, &req(None, f)).unwrap(), "tag:\"electronic\"");
        }
    }

    #[test]
    fn query_and_filters_combine_in_order() {
        let f = Filters {
            status: Some("official".into()),
            country: Some("DE".into()),
            ..Default::default()
        };
        assert_eq!(
            compile(Index::Recording, &req(Some("rammstein"), f)).unwrap(),
            "rammstein AND status:\"official\" AND country:\"DE\""
        );
    }

    #[test]
    fn free_text_lowercases_lucene_operator_words() {
        assert_eq!(
            compile(
                Index::Artist,
                &req(Some("AND OR NOT"), Filters::default())
            )
            .unwrap(),
            "and or not"
        );
        assert_eq!(
            compile(
                Index::ReleaseGroup,
                &req(Some("ANDROID NOT FOR OR NOTHING AND"), Filters::default())
            )
            .unwrap(),
            "ANDROID not FOR or NOTHING and"
        );
    }

    #[test]
    fn empty_request_rejected() {
        assert!(compile(Index::Artist, &SearchRequest::default()).is_err());
    }
}
