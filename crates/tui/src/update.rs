use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::message::Message;
use crate::model::Model;

/// Applies a message; may return a follow-up message.
pub fn update(model: &mut Model, message: Message) -> Option<Message> {
    match message {
        Message::Key(key) => on_key(key),
        Message::Quit => {
            model.running = false;
            None
        }
    }
}

fn on_key(key: KeyEvent) -> Option<Message> {
    match key.code {
        KeyCode::Char('q') | KeyCode::Esc => Some(Message::Quit),
        KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => Some(Message::Quit),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use polito_students_core::Environment;
    use polito_students_core::config::Config;
    use polito_students_core::paths::Paths;

    use super::*;

    fn model() -> anyhow::Result<Model> {
        Ok(Model::new(Environment {
            paths: Paths::discover()?,
            config: Config::default(),
        }))
    }

    #[test]
    fn q_quits() -> anyhow::Result<()> {
        let mut model = model()?;
        let mut next = Some(Message::Key(KeyEvent::from(KeyCode::Char('q'))));
        while let Some(message) = next {
            next = update(&mut model, message);
        }
        assert!(!model.running);
        Ok(())
    }

    #[test]
    fn other_keys_do_nothing() -> anyhow::Result<()> {
        let mut model = model()?;
        let next = update(&mut model, Message::Key(KeyEvent::from(KeyCode::Char('x'))));
        assert_eq!(next, None);
        assert!(model.running);
        Ok(())
    }
}
