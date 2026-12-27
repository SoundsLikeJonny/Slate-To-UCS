//! `POST /shutdown` over IPC.
//!
//! The client holds the endpoint and the token, so neither crosses the IPC boundary. The
//! engine answers `{schema_version, ok}`; this module turns that answer into the reply the
//! contract declares so the front end can validate it like every other route.

use slate_engine::{Client, SCHEMA_VERSION};

use crate::ShellError;

/// The `/shutdown` reply the contract declares.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct ShutdownReply {
    /// Contract version the reply was built against.
    pub schema_version: u32,
    /// Whether the engine accepted the stop.
    pub ok: bool,
}

/// Ask the engine to stop.
///
/// The client returns only after a 200 and discards the body, so `ok` reports that the
/// engine accepted the stop rather than echoing a field the client never parsed.
///
/// # Errors
///
/// Returns [`ShellError::Engine`] with the `unauthorised` kind on 401 and the `status` kind
/// for any other non-200 answer.
pub fn shutdown(client: &Client) -> Result<ShutdownReply, ShellError> {
    client.shutdown()?;
    Ok(ShutdownReply {
        schema_version: SCHEMA_VERSION,
        ok: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stub::{client_on, spawn_router};

    #[test]
    fn shutdown_posts_and_reports_the_contract_reply() {
        let port = spawn_router(1, |line| {
            assert_eq!(line, "POST /shutdown HTTP/1.1");
            (200, r#"{"schema_version":1,"ok":true}"#.to_string())
        });

        let reply = shutdown(&client_on(port)).expect("shutdown");

        assert_eq!(
            reply,
            ShutdownReply {
                schema_version: 1,
                ok: true,
            }
        );
    }

    #[test]
    fn a_rejected_token_keeps_the_unauthorised_kind() {
        let port = spawn_router(1, |_| (401, "{}".to_string()));

        let err = shutdown(&client_on(port)).expect_err("401");

        assert_eq!(err.kind(), "unauthorised");
        assert!(
            matches!(
                err,
                ShellError::Engine(slate_engine::EngineError::Unauthorised)
            ),
            "got {err:?}"
        );
    }

    #[test]
    fn a_server_error_reports_the_status_kind() {
        let port = spawn_router(1, |_| (500, "{}".to_string()));

        let err = shutdown(&client_on(port)).expect_err("500");

        assert_eq!(err.kind(), "status");
        assert!(
            matches!(
                err,
                ShellError::Engine(slate_engine::EngineError::Status { status: 500, .. })
            ),
            "got {err:?}"
        );
    }
}
