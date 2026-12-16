//! Builds the SDK client from the configuration and the saved session.

use anyhow::{Context, Result};
use polito_client::PolitoClient;

use crate::config::Config;
use crate::secrets;

const USER_AGENT: &str = concat!("polito-students/", env!("CARGO_PKG_VERSION"));

pub async fn build(config: &Config) -> Result<PolitoClient> {
    let client = build_unauthenticated(config)?;
    if let Some(stored) = secrets::load_session().await? {
        client.auth().restore(stored.to_session()?);
    }
    Ok(client)
}

pub fn build_unauthenticated(config: &Config) -> Result<PolitoClient> {
    let mut builder = PolitoClient::builder().user_agent(USER_AGENT);
    if let Some(base_path) = &config.api.base_path {
        builder = builder.base_path(base_path);
    }
    if let Some(language) = config.api.language {
        builder = builder.language(language);
    }
    builder.build().context("cannot build the API client")
}
