//! Event loop: terminal events and background results become messages.

use anyhow::Result;
use crossterm::event::{Event, EventStream, KeyEventKind};
use futures::StreamExt;
use polito_students_core::Environment;
use ratatui::DefaultTerminal;
use tokio::sync::mpsc;

use crate::message::Message;
use crate::model::Model;
use crate::{update, view};

pub async fn run(mut terminal: DefaultTerminal, env: Environment) -> Result<()> {
    let mut model = Model::new(env);
    let mut events = EventStream::new();
    // background tasks (API calls) report back here
    let (_tx, mut rx) = mpsc::unbounded_channel::<Message>();

    while model.running {
        terminal.draw(|frame| view::view(&model, frame))?;

        let message = tokio::select! {
            event = events.next() => match event {
                Some(event) => from_event(event?),
                None => Some(Message::Quit),
            },
            Some(message) = rx.recv() => Some(message),
        };

        let mut next = message;
        while let Some(message) = next {
            next = update::update(&mut model, message);
        }
    }
    Ok(())
}

fn from_event(event: Event) -> Option<Message> {
    match event {
        Event::Key(key) if key.kind == KeyEventKind::Press => Some(Message::Key(key)),
        _ => None,
    }
}
