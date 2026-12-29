//! The two taxonomy lookups over IPC.
//!
//! Both routes are read-only and both need the token, which the client holds. The front end
//! sends a query or a CatID and receives the engine's own entries.

use slate_engine::{Client, TaxonomyEntry};

use crate::ShellError;

/// Search the UCS list for entries matching `query`.
///
/// `limit` is passed to the engine unchanged: the engine owns the accepted range, so a limit
/// it refuses comes back as [`ShellError::Engine`] rather than being silently clamped here.
///
/// # Errors
///
/// Returns [`ShellError::Engine`] for every failure the client reports.
pub fn taxonomy_search(
    client: &Client,
    query: &str,
    limit: usize,
) -> Result<Vec<TaxonomyEntry>, ShellError> {
    Ok(client.taxonomy_search(query, limit)?)
}

/// Look up one CatID.
///
/// # Errors
///
/// Returns [`ShellError::Engine`] with the `status` kind and a 404 for an unknown CatID.
pub fn taxonomy_entry(client: &Client, cat_id: &str) -> Result<TaxonomyEntry, ShellError> {
    Ok(client.taxonomy_entry(cat_id)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stub::{client_on, spawn_router};

    const ENTRY: &str = concat!(
        r#"{"cat_id":"WNDWSlam","category":"WNDW","subcategory":"Slam","#,
        r#""cat_short":"WNDWSlam","explanation":"A window slam"}"#
    );

    #[test]
    fn search_returns_the_entries() {
        let port = spawn_router(1, |line| {
            assert_eq!(line, "GET /taxonomy/search?q=window&limit=5 HTTP/1.1");
            (
                200,
                format!(r#"{{"schema_version":1,"entries":[{ENTRY}]}}"#),
            )
        });

        let entries = taxonomy_search(&client_on(port), "window", 5).expect("search");

        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].cat_id, "WNDWSlam");
        assert_eq!(entries[0].explanation, "A window slam");
    }

    #[test]
    fn search_passes_a_zero_limit_through() {
        let port = spawn_router(1, |line| {
            assert_eq!(line, "GET /taxonomy/search?q=window&limit=0 HTTP/1.1");
            (200, r#"{"schema_version":1,"entries":[]}"#.to_string())
        });

        let entries = taxonomy_search(&client_on(port), "window", 0).expect("search");

        assert!(entries.is_empty());
    }

    #[test]
    fn search_encodes_a_query_with_a_space() {
        let port = spawn_router(1, |line| {
            assert_eq!(line, "GET /taxonomy/search?q=door%20creak&limit=1 HTTP/1.1");
            (200, r#"{"schema_version":1,"entries":[]}"#.to_string())
        });

        taxonomy_search(&client_on(port), "door creak", 1).expect("search");
    }

    #[test]
    fn a_rejected_token_keeps_the_unauthorised_kind() {
        let port = spawn_router(1, |_| (401, "{}".to_string()));

        let err = taxonomy_search(&client_on(port), "window", 5).expect_err("401");

        assert_eq!(err.kind(), "unauthorised");
    }

    #[test]
    fn entry_returns_one_entry() {
        let port = spawn_router(1, |line| {
            assert_eq!(line, "GET /taxonomy/WNDWSlam HTTP/1.1");
            (200, format!(r#"{{"schema_version":1,"entry":{ENTRY}}}"#))
        });

        let entry = taxonomy_entry(&client_on(port), "WNDWSlam").expect("entry");

        assert_eq!(entry.cat_id, "WNDWSlam");
        assert_eq!(entry.category, "WNDW");
    }

    #[test]
    fn an_unknown_cat_id_reports_the_status_kind() {
        let port = spawn_router(1, |_| (404, "{}".to_string()));

        let err = taxonomy_entry(&client_on(port), "NOSUCHID").expect_err("404");

        assert_eq!(err.kind(), "status");
        assert!(
            matches!(
                err,
                ShellError::Engine(slate_engine::EngineError::Status { status: 404, .. })
            ),
            "got {err:?}"
        );
    }
}
