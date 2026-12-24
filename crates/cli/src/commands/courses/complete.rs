//! Tab completion in the files shell: command names, then remote paths.

use std::sync::Arc;

use rustyline::completion::{Completer, Pair};
use rustyline::{Context, Helper, Highlighter, Hinter, Validator};

use super::shell::COMMANDS;
use super::tree::{Node, RemotePath, Tree, entry_name};

#[derive(Helper, Hinter, Highlighter, Validator)]
pub struct ShellHelper {
    tree: Arc<Tree>,
    /// The shell's remote directory, updated before every prompt.
    pub cwd: RemotePath,
}

impl ShellHelper {
    pub fn new(tree: Arc<Tree>) -> Self {
        Self {
            tree,
            cwd: RemotePath::root(),
        }
    }

    fn candidates(&self, line: &str, pos: usize) -> (usize, Vec<Pair>) {
        let Some(before) = line.get(..pos) else {
            return (pos, Vec::new());
        };
        let start = word_start(before);
        let (Some(head), Some(word)) = (before.get(..start), before.get(start..)) else {
            return (pos, Vec::new());
        };
        let word = unescape(word);

        let words = shlex::split(head)
            .unwrap_or_else(|| head.split_whitespace().map(str::to_owned).collect());
        let candidates = match words.first().map(String::as_str) {
            None => complete_command(&word),
            // local paths: not completed for now
            Some("cd") => self.complete_path(&word, true),
            // the first argument is a local path, not completed for now
            Some("lcd") if words.len() == 1 => Vec::new(),
            Some("lcd") => self.complete_path(&word, true),
            // the second argument is a local name
            Some("lname") if words.len() > 1 => Vec::new(),
            Some(_) => self.complete_path(&word, false),
        };
        (start, candidates)
    }

    fn complete_path(&self, word: &str, dirs_only: bool) -> Vec<Pair> {
        let (dir_part, prefix) = match word.rfind('/') {
            Some(i) => word.split_at(i + 1),
            None => ("", word),
        };
        let dir = self.cwd.resolve(dir_part);
        let Some(Node::Dir(entries)) = self.tree.lookup(&dir) else {
            return Vec::new();
        };
        entries
            .iter()
            .map(|entry| {
                let name = entry_name(entry);
                let is_dir = self
                    .tree
                    .lookup(&dir.join(name))
                    .is_some_and(|n| n.is_dir());
                (name, is_dir)
            })
            .filter(|(name, is_dir)| name.starts_with(prefix) && (*is_dir || !dirs_only))
            .map(|(name, is_dir)| {
                let suffix = if is_dir { "/" } else { "" };
                Pair {
                    display: format!("{name}{suffix}"),
                    replacement: format!("{}{suffix}", escape(&format!("{dir_part}{name}"))),
                }
            })
            .collect()
    }
}

impl Completer for ShellHelper {
    type Candidate = Pair;

    fn complete(
        &self,
        line: &str,
        pos: usize,
        _ctx: &Context<'_>,
    ) -> rustyline::Result<(usize, Vec<Pair>)> {
        Ok(self.candidates(line, pos))
    }
}

fn complete_command(word: &str) -> Vec<Pair> {
    COMMANDS
        .iter()
        .filter(|command| command.starts_with(word))
        .map(|command| Pair {
            display: (*command).to_owned(),
            replacement: format!("{command} "),
        })
        .collect()
}

/// Byte offset where the word under the cursor starts: after the last
/// whitespace that is neither quoted nor escaped.
fn word_start(before: &str) -> usize {
    let mut start = 0;
    let mut quote = None;
    let mut escaped = false;
    for (i, c) in before.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match (c, quote) {
            ('\\', q) if q != Some('\'') => escaped = true,
            ('\'' | '"', None) => quote = Some(c),
            (c, Some(q)) if c == q => quote = None,
            (c, None) if c.is_whitespace() => start = i + c.len_utf8(),
            _ => {}
        }
    }
    start
}

/// The word as the shell will read it: quotes and backslashes removed,
/// an unterminated quote accepted.
fn unescape(word: &str) -> String {
    let mut out = String::with_capacity(word.len());
    let mut quote = None;
    let mut escaped = false;
    for c in word.chars() {
        if escaped {
            out.push(c);
            escaped = false;
            continue;
        }
        match (c, quote) {
            ('\\', q) if q != Some('\'') => escaped = true,
            ('\'' | '"', None) => quote = Some(c),
            (c, Some(q)) if c == q => quote = None,
            (c, _) => out.push(c),
        }
    }
    out
}

fn escape(word: &str) -> String {
    let mut out = String::with_capacity(word.len());
    for c in word.chars() {
        if c.is_whitespace() || matches!(c, '\\' | '\'' | '"' | '#') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::tree::tests::sample;
    use super::*;

    fn replacements(helper: &ShellHelper, line: &str) -> (usize, Vec<String>) {
        let (start, pairs) = helper.candidates(line, line.len());
        (start, pairs.into_iter().map(|p| p.replacement).collect())
    }

    #[test]
    fn first_word_completes_commands() {
        let helper = ShellHelper::new(Arc::new(sample()));
        assert_eq!(
            replacements(&helper, "do"),
            (0, vec!["download ".to_owned()])
        );
        assert_eq!(
            replacements(&helper, "l").1,
            ["ls ", "lcd ", "lpwd ", "lname ", "lunset "]
        );
    }

    #[test]
    fn other_words_complete_remote_paths() {
        let helper = ShellHelper::new(Arc::new(sample()));
        assert_eq!(
            replacements(&helper, "cd sl"),
            (3, vec!["slides/".to_owned()])
        );
        assert_eq!(
            replacements(&helper, "get slides/ex"),
            (4, vec!["slides/extra/".to_owned()])
        );
        assert_eq!(
            replacements(&helper, "get labs/lab1"),
            (
                4,
                vec![
                    "labs/lab1.pdf".to_owned(),
                    "labs/lab1\\ solution.zip".to_owned()
                ]
            )
        );
    }

    #[test]
    fn completion_is_relative_to_cwd() {
        let mut helper = ShellHelper::new(Arc::new(sample()));
        helper.cwd = RemotePath::root().resolve("slides");
        assert_eq!(replacements(&helper, "ls ex").1, ["extra/"]);
        assert_eq!(replacements(&helper, "ls ../sy").1, ["../syllabus.pdf"]);
    }

    #[test]
    fn escaped_and_quoted_words_are_one_word() {
        let helper = ShellHelper::new(Arc::new(sample()));
        assert_eq!(
            replacements(&helper, "get labs/lab1\\ s"),
            (4, vec!["labs/lab1\\ solution.zip".to_owned()])
        );
        assert_eq!(
            replacements(&helper, "get 'labs/lab1 s"),
            (4, vec!["labs/lab1\\ solution.zip".to_owned()])
        );
    }

    #[test]
    fn escape_roundtrips_through_the_shell_parser() {
        for name in ["lab1 solution.zip", "it's \"quoted\"", "a\\b", "#1"] {
            let line = format!("get {}", escape(name));
            assert_eq!(
                shlex::split(&line),
                Some(vec!["get".to_owned(), name.to_owned()])
            );
        }
    }

    #[test]
    fn cd_completes_directories_only() {
        let helper = ShellHelper::new(Arc::new(sample()));
        assert_eq!(replacements(&helper, "cd s").1, ["slides/"]);
        assert_eq!(replacements(&helper, "ls s").1, ["slides/", "syllabus.pdf"]);
    }

    #[test]
    fn local_paths_are_not_completed() {
        let helper = ShellHelper::new(Arc::new(sample()));
        assert!(replacements(&helper, "lcd sl").1.is_empty());
        assert!(replacements(&helper, "lname slides sl").1.is_empty());
        assert_eq!(replacements(&helper, "lcd 'my dir' s").1, ["slides/"]);
    }
}
