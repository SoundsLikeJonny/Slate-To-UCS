//! `POST /parse` over IPC.
//!
//! The client holds the endpoint and the token, so neither crosses the IPC boundary. This
//! module is the whole of the command's logic; the Tauri crate only forwards the texts.

use slate_engine::{Client, SlateFields};

use crate::ShellError;

/// Parse slate descriptions into their fields.
///
/// # Errors
///
/// Returns [`ShellError::Engine`] for every failure the client reports, including
/// [`slate_engine::EngineError::RequestTooLarge`] when the batch exceeds the engine's cap.
pub fn parse_slates(client: &Client, texts: &[String]) -> Result<Vec<SlateFields>, ShellError> {
    Ok(client.parse(texts)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stub::{client_on, spawn_router};

    #[test]
    fn parse_returns_the_slate_fields() {
        let port = spawn_router(1, |line| {
            assert_eq!(line, "POST /parse HTTP/1.1");
            (
                200,
                r#"{"schema_version":1,"slates":[{"description":"door creak","take":"3"}]}"#
                    .to_string(),
            )
        });

        let slates = parse_slates(&client_on(port), &["door creak".to_string()]).expect("parse");

        assert_eq!(slates.len(), 1);
        assert_eq!(slates[0].description, "door creak");
        assert_eq!(slates[0].take.as_deref(), Some("3"));
    }

    #[test]
    fn an_empty_batch_is_refused_before_it_is_sent() {
        let port = spawn_router(0, |_| (200, String::new()));

        let err = parse_slates(&client_on(port), &[]).expect_err("empty batch");

        assert_eq!(err.kind(), "request_too_large");
        assert!(
            matches!(
                err,
                ShellError::Engine(slate_engine::EngineError::RequestTooLarge(_))
            ),
            "got {err:?}"
        );
    }

    #[test]
    fn a_rejected_token_keeps_the_unauthorised_kind() {
        let port = spawn_router(1, |_| (401, "{}".to_string()));

        let err = parse_slates(&client_on(port), &["door creak".to_string()]).expect_err("401");

        assert_eq!(err.kind(), "unauthorised");
        assert!(
            matches!(
                err,
                ShellError::Engine(slate_engine::EngineError::Unauthorised)
            ),
            "got {err:?}"
        );
    }
}
