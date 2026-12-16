//! `polito auth`: login, logout and session status (SDK module `auth`).

use std::io::{self, Write};

use anyhow::{Context, Result, bail};
use clap::Subcommand;
use polito_students_core::{Environment, client, secrets, session};

#[derive(Debug, Subcommand)]
pub enum AuthCommand {
    /// Log in with username and password
    Login,
    /// Revoke the session on the server and remove it from the keyring
    Logout,
    /// Show the saved session
    Status,
}

pub async fn run(command: AuthCommand, env: &Environment) -> Result<()> {
    match command {
        AuthCommand::Login => login(env).await,
        AuthCommand::Logout => logout(env).await,
        AuthCommand::Status => status().await,
    }
}

async fn login(env: &Environment) -> Result<()> {
    if let Some(stored) = secrets::load_session().await? {
        println!(
            "Already logged in as {}: run `polito auth logout` to change account",
            stored.username
        );
        return Ok(());
    }

    let (username, password) = tokio::task::spawn_blocking(ask_credentials)
        .await
        .context("credential prompt aborted")??;
    let client = client::build_unauthenticated(&env.config)?;
    let session = session::login(&client, &username, password).await?;

    println!("Logged in as {}", session.username());
    Ok(())
}

/// Username on standard input, password on the terminal without echo.
fn ask_credentials() -> Result<(String, String)> {
    print!("Username: ");
    io::stdout()
        .flush()
        .context("cannot write to standard output")?;
    let mut username = String::new();
    if io::stdin()
        .read_line(&mut username)
        .context("cannot read the username")?
        == 0
    {
        bail!("no username given");
    }
    let username = username.trim();
    if username.is_empty() {
        bail!("no username given");
    }

    let password = rpassword::prompt_password("Password: ").context("cannot read the password")?;
    if password.is_empty() {
        bail!("no password given");
    }
    Ok((username.to_owned(), password))
}

async fn logout(env: &Environment) -> Result<()> {
    let client = client::build(&env.config).await?;
    if !client.is_authenticated() {
        println!("Not logged in");
        return Ok(());
    }
    session::logout(&client).await?;
    println!("Logged out");
    Ok(())
}

async fn status() -> Result<()> {
    match secrets::load_session().await? {
        Some(stored) => {
            println!("Logged in as {} ({})", stored.username, stored.kind);
        }
        None => println!("Not logged in"),
    }
    Ok(())
}
