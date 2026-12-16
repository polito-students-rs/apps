//! Session lifecycle shared by the interfaces: the keyring follows the client.

use anyhow::{Context, Result};
use polito_client::auth::Credentials;
use polito_client::{PolitoClient, Session};

use crate::secrets::{self, StoredSession};

const STUDENT_EMAIL_DOMAIN: &str = "studenti.polito.it";

/// Logs in with username and password and saves the session in the keyring.
///
/// If the switch or the keyring fails, the token just obtained is revoked on
/// the server, so no valid token is left without an owner.
pub async fn login(client: &PolitoClient, username: &str, password: String) -> Result<Session> {
    let session = client
        .auth()
        .login(Credentials::basic(username, password))
        .await
        .context("login failed")?;

    let finished = finish_login(client, username, session).await;
    if finished.is_err() {
        // best effort: the error that matters is the one being returned
        let _revoked = client.auth().logout().await;
    }
    finished
}

async fn finish_login(client: &PolitoClient, username: &str, session: Session) -> Result<Session> {
    let session = match career_to_switch(username, session.username()) {
        Some(career) => client
            .auth()
            .switch_career(career)
            .await
            .with_context(|| format!("cannot switch to the career {career}"))?,
        None => session,
    };
    persist(&session).await?;
    Ok(session)
}

fn career_to_switch<'a>(typed: &'a str, logged_in: &str) -> Option<&'a str> {
    career_username(typed).filter(|career| !career.eq_ignore_ascii_case(logged_in))
}

fn career_username(typed: &str) -> Option<&str> {
    match typed.split_once('@') {
        None => Some(typed),
        Some((matricola, domain))
            if !matricola.is_empty() && domain.eq_ignore_ascii_case(STUDENT_EMAIL_DOMAIN) =>
        {
            Some(matricola)
        }
        Some(_) => None,
    }
}

/// Saves a session obtained from login or career switch.
pub async fn persist(session: &Session) -> Result<()> {
    secrets::save_session(StoredSession::from(session)).await
}

/// Revokes the token server side, then removes it from the keyring.
///
/// The keyring entry is removed even when the server request fails, so no
/// token is left behind; the server error is reported afterwards.
pub async fn logout(client: &PolitoClient) -> Result<()> {
    let revoked = client
        .auth()
        .logout()
        .await
        .context("cannot revoke the session on the server");
    secrets::delete_session().await?;
    revoked
}

#[cfg(test)]
mod tests {
    use super::{career_to_switch, career_username};

    #[test]
    fn same_username_needs_no_switch() {
        assert_eq!(career_to_switch("s123456", "s123456"), None);
    }

    #[test]
    fn case_does_not_matter() {
        assert_eq!(career_to_switch("S123456", "s123456"), None);
    }

    #[test]
    fn other_career_needs_a_switch() {
        assert_eq!(career_to_switch("s123456", "d654321"), Some("s123456"));
    }

    #[test]
    fn student_email_stands_for_its_matricola() {
        assert_eq!(
            career_username("s123456@studenti.polito.it"),
            Some("s123456")
        );
        assert_eq!(
            career_username("s123456@Studenti.Polito.IT"),
            Some("s123456")
        );
        assert_eq!(
            career_to_switch("s123456@studenti.polito.it", "s123456"),
            None
        );
        assert_eq!(
            career_to_switch("s123456@studenti.polito.it", "d654321"),
            Some("s123456")
        );
    }

    #[test]
    fn other_emails_name_no_career() {
        assert_eq!(career_username("someone@polito.it"), None);
        assert_eq!(career_username("@studenti.polito.it"), None);
        assert_eq!(career_to_switch("someone@polito.it", "d654321"), None);
    }
}
