use std::io::{self, Write};

use anyhow::{Context, Result};
use tabwriter::TabWriter;

pub const EMPTY: &str = "-";
const PADDING: usize = 2;

pub struct Table {
    headers: Vec<&'static str>,
    rows: Vec<Vec<String>>,
}

impl Table {
    pub fn new(headers: &[&'static str]) -> Self {
        Self {
            headers: headers.to_vec(),
            rows: Vec::new(),
        }
    }

    pub fn row<I, S>(&mut self, cells: I)
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.rows.push(cells.into_iter().map(Into::into).collect());
    }

    pub fn print(&self) -> Result<()> {
        let stdout = io::stdout();
        self.write(stdout.lock())
            .context("cannot write to standard output")
    }

    pub fn write<W: Write>(&self, out: W) -> io::Result<()> {
        let mut writer = TabWriter::new(out).padding(PADDING);
        write_line(&mut writer, self.headers.iter().copied())?;
        for row in &self.rows {
            write_line(&mut writer, row.iter().map(String::as_str))?;
        }
        writer.flush()
    }
}

fn write_line<'a, W: Write>(out: &mut W, cells: impl Iterator<Item = &'a str>) -> io::Result<()> {
    let line = cells.map(clean).collect::<Vec<_>>().join("\t");
    writeln!(out, "{line}")
}

fn clean(cell: &str) -> String {
    let cell = cell
        .split(|c: char| c.is_whitespace())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if cell.is_empty() {
        EMPTY.to_owned()
    } else {
        cell
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render(table: &Table) -> Result<String> {
        let mut out = Vec::new();
        table.write(&mut out)?;
        Ok(String::from_utf8(out)?)
    }

    #[test]
    fn columns_are_aligned_with_spaces() -> Result<()> {
        let mut table = Table::new(&["ID", "NAME"]);
        table.row(["1", "Analisi matematica I"]);
        table.row(["1234", "Fisica"]);
        assert_eq!(
            render(&table)?,
            "ID    NAME\n1     Analisi matematica I\n1234  Fisica\n"
        );
        Ok(())
    }

    #[test]
    fn empty_values_become_a_dash() -> Result<()> {
        let mut table = Table::new(&["ID", "NAME"]);
        table.row(["", "Tesi"]);
        assert_eq!(render(&table)?, "ID  NAME\n-   Tesi\n");
        Ok(())
    }

    #[test]
    fn tabs_and_newlines_do_not_break_records() -> Result<()> {
        let mut table = Table::new(&["A", "B"]);
        table.row(["x\ty", "first\nsecond  line"]);
        assert_eq!(render(&table)?, "A    B\nx y  first second line\n");
        Ok(())
    }

    #[test]
    fn no_table_drawing_characters() -> Result<()> {
        let mut table = Table::new(&["A"]);
        table.row(["value"]);
        let text = render(&table)?;
        assert!(!text.contains(['|', '+', '─', '│']));
        Ok(())
    }
}
