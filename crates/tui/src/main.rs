//! `polito-tui`: terminal interface, The Elm Architecture.
//!
//! - [`model`]: application state
//! - [`message`]: everything that can happen
//! - [`update`]: state transitions
//! - [`view`]: rendering, a pure function of the model

mod app;
mod message;
mod model;
mod update;
mod view;

use std::process::ExitCode;

use polito_students_core::Environment;

#[tokio::main]
async fn main() -> ExitCode {
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e:#}");
            ExitCode::FAILURE
        }
    }
}

async fn run() -> anyhow::Result<()> {
    let env = Environment::load()?;
    let terminal = ratatui::init();
    let result = app::run(terminal, env).await;
    ratatui::restore();
    result
}
