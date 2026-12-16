use polito_students_core::Environment;

#[derive(Debug)]
pub struct Model {
    pub running: bool,
    pub env: Environment,
}

impl Model {
    pub fn new(env: Environment) -> Self {
        Self { running: true, env }
    }
}
