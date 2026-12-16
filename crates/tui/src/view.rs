use ratatui::Frame;
use ratatui::layout::Alignment;
use ratatui::text::Line;
use ratatui::widgets::{Block, Paragraph};

use crate::model::Model;

pub fn view(model: &Model, frame: &mut Frame) {
    let config = model.env.paths.config_file();
    let text = vec![
        Line::from(format!("config: {}", config.display())),
        Line::from(""),
        Line::from("q / Esc: quit"),
    ];
    let block = Block::bordered().title(" polito-students ");
    frame.render_widget(
        Paragraph::new(text).block(block).alignment(Alignment::Left),
        frame.area(),
    );
}
