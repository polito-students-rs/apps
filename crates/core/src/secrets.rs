//! Secrets in the system keyring, and only there.
//! If no keyring is available, every operation fails.

use std::fmt;

use anyhow::{Context, Result};
use keyring::{Entry, Error};
use polito_client::Session;
use serde::{Deserialize, Serialize};
use tokio::runtime::Handle;

const SERVICE: &str = "polito-students";
const SESSION_ENTRY: &str = "session";

/// Session as saved in the keyring.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct StoredSession {
    pub username: String,
    pub kind: String,
    pub client_id: String,
    pub token: String,
}

impl From<&Session> for StoredSession {
    fn from(session: &Session) -> Self {
        Self {
            username: session.username().to_owned(),
            kind: session.kind().to_owned(),
            client_id: session.client_id().to_owned(),
            token: session.token().to_owned(),
        }
    }
}

impl StoredSession {
    /// Session to resume with `client.auth().restore(..)`.
    pub fn to_session(&self) -> Result<Session> {
        Session::restore(
            self.username.as_str(),
            self.kind.as_str(),
            self.client_id.as_str(),
            self.token.as_str(),
        )
        .context("invalid session in the keyring")
    }
}

// the token never ends up in logs
impl fmt::Debug for StoredSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StoredSession")
            .field("username", &self.username)
            .field("kind", &self.kind)
            .field("client_id", &self.client_id)
            .field("token", &"<redacted>")
            .finish()
    }
}

pub async fn save_session(session: StoredSession) -> Result<()> {
    blocking(move || {
        let json = serde_json::to_string(&session).context("cannot encode the session")?;
        entry(SESSION_ENTRY)?
            .set_password(&json)
            .context("cannot save the session in the keyring")
    })
    .await
}

/// `None` when no session is saved.
pub async fn load_session() -> Result<Option<StoredSession>> {
    blocking(|| match entry(SESSION_ENTRY)?.get_password() {
        Ok(json) => serde_json::from_str(&json)
            .map(Some)
            // no details: the payload carries the token
            .map_err(|_| anyhow::anyhow!("corrupted session in the keyring")),
        Err(Error::NoEntry) => Ok(None),
        Err(e) => Err(e).context("cannot read the session from the keyring"),
    })
    .await
}

/// Removes the saved session; nothing to remove is not an error.
pub async fn delete_session() -> Result<()> {
    blocking(|| match entry(SESSION_ENTRY)?.delete_credential() {
        Ok(()) | Err(Error::NoEntry) => Ok(()),
        Err(e) => Err(e).context("cannot delete the session from the keyring"),
    })
    .await
}

fn entry(name: &str) -> Result<Entry> {
    Entry::new(SERVICE, name).context("system keyring not available")
}

/// Runs a keyring operation on tokio's blocking pool.
async fn blocking<T, F>(operation: F) -> Result<T>
where
    F: FnOnce() -> Result<T> + Send + 'static,
    T: Send + 'static,
{
    let runtime = Handle::try_current().context("keyring access needs a tokio runtime")?;
    runtime
        .spawn_blocking(operation)
        .await
        .context("keyring operation aborted")?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_redacts_token() {
        let session = StoredSession {
            username: "s123456".to_owned(),
            kind: "student".to_owned(),
            client_id: "id".to_owned(),
            token: "secret-token".to_owned(),
        };
        let debug = format!("{session:?}");
        assert!(!debug.contains("secret-token"));
        assert!(debug.contains("<redacted>"));
    }

    #[test]
    fn roundtrip_through_sdk_session() -> Result<()> {
        let stored = StoredSession {
            username: "s123456".to_owned(),
            kind: "student".to_owned(),
            client_id: "id".to_owned(),
            token: "token".to_owned(),
        };
        assert_eq!(StoredSession::from(&stored.to_session()?), stored);
        Ok(())
    }

    #[test]
    fn unusable_token_is_rejected() {
        let stored = StoredSession {
            username: "s123456".to_owned(),
            kind: "student".to_owned(),
            client_id: "id".to_owned(),
            token: String::new(),
        };
        assert!(stored.to_session().is_err());
    }

    #[tokio::test]
    async fn blocking_returns_the_operation_result() -> Result<()> {
        assert_eq!(blocking(|| Ok(42)).await?, 42);
        Ok(())
    }

    #[tokio::test]
    #[allow(clippy::panic)]
    async fn blocking_turns_a_panic_into_an_error() {
        let result: Result<()> = blocking(|| panic!("keyring backend bug")).await;
        assert!(result.is_err());
    }
}
