//! Compiler diagnostics: values (never panics) carrying a source span, rendered as
//! `file:line:col: error: ...` with the offending line and a caret underneath.
//!
//! The main reader is an LLM, so messages say what was found and what was expected, and notes
//! say what is allowed there (docs/STYLE.md, "Compiler diagnostics").

use std::path::PathBuf;

use super::source::{SourceMap, Span};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Severity {
    Error,
    Warning,
}

/// Files a diagnostic carries (name, bytes).
pub type Attachments = Vec<(String, Vec<u8>)>;

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Diagnostic {
    pub severity: Severity,
    /// Where it happened. `None` only for whole-file problems such as an unreadable file,
    /// in which case `path` names the file.
    pub span: Option<Span>,
    pub path: Option<PathBuf>,
    pub message: String,
    /// Extra lines: what is allowed here, where a related thing was opened, hints.
    pub notes: Vec<String>,
    /// Related places, rendered as `note: file:line:col: text` (e.g. where a block was opened).
    pub labels: Vec<(Span, String)>,
    /// Files that explain it (a picture), by file name: the command writes them into its
    /// output folder and says where. (Boxed: most diagnostics have none.)
    pub files: Option<Box<Attachments>>,
}

impl Diagnostic {
    pub fn error(span: Span, message: impl Into<String>) -> Diagnostic {
        Diagnostic {
            severity: Severity::Error,
            span: Some(span),
            path: None,
            message: message.into(),
            notes: Vec::new(),
            labels: Vec::new(),
            files: None,
        }
    }

    pub fn warning(span: Span, message: impl Into<String>) -> Diagnostic {
        Diagnostic {
            severity: Severity::Warning,
            ..Diagnostic::error(span, message)
        }
    }

    /// An error about a whole file (it could not be read, for example).
    pub fn file_error(path: PathBuf, message: impl Into<String>) -> Diagnostic {
        Diagnostic {
            severity: Severity::Error,
            span: None,
            path: Some(path),
            message: message.into(),
            notes: Vec::new(),
            labels: Vec::new(),
            files: None,
        }
    }

    pub fn note(mut self, note: impl Into<String>) -> Diagnostic {
        self.notes.push(note.into());
        self
    }

    /// Attaches a file (a picture) for the command to write next to its output.
    pub fn file(mut self, name: impl Into<String>, bytes: Vec<u8>) -> Diagnostic {
        self.files
            .get_or_insert_with(Default::default)
            .push((name.into(), bytes));
        self
    }

    pub fn label(mut self, span: Span, text: impl Into<String>) -> Diagnostic {
        self.labels.push((span, text.into()));
        self
    }

    pub fn is_error(&self) -> bool {
        self.severity == Severity::Error
    }

    /// Renders the diagnostic with its location and source line.
    pub fn render(&self, sources: &SourceMap) -> String {
        let label = match self.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
        };
        let mut out = String::new();
        match self.span {
            Some(span) => {
                let file = sources.get(span.file);
                let (line, col) = file.line_col(span.start as usize);
                out.push_str(&format!(
                    "{}:{}:{}: {}: {}\n",
                    file.path.display(),
                    line,
                    col,
                    label,
                    self.message
                ));
                let text = file.line_text(line);
                let gutter = line.to_string();
                out.push_str(&format!("{gutter} | {text}\n"));
                // Underline the span, but only on its first line.
                let (end_line, end_col) = file.line_col(span.end as usize);
                let width = if end_line == line && end_col > col {
                    end_col - col
                } else {
                    1
                };
                let pad: String = text
                    .chars()
                    .take(col - 1)
                    .map(|c| if c == '\t' { '\t' } else { ' ' })
                    .collect();
                out.push_str(&format!(
                    "{} | {}{}\n",
                    " ".repeat(gutter.len()),
                    pad,
                    "^".repeat(width)
                ));
            }
            None => {
                let path = self
                    .path
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "<unknown>".into());
                out.push_str(&format!("{path}: {label}: {}\n", self.message));
            }
        }
        for (span, text) in &self.labels {
            let file = sources.get(span.file);
            let (line, col) = file.line_col(span.start as usize);
            out.push_str(&format!(
                "  note: {}:{}:{}: {}\n",
                file.path.display(),
                line,
                col,
                text
            ));
        }
        for note in &self.notes {
            out.push_str(&format!("  note: {note}\n"));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_shows_location_line_and_caret() {
        let mut sources = SourceMap::new();
        let id = sources.add("x.rml".into(), "let a = 1;\nlet b = ;\n".into());
        let d = Diagnostic::error(Span::new(id, 19, 20), "expected an expression, found `;`")
            .note("allowed here: a value");
        assert_eq!(
            d.render(&sources),
            "x.rml:2:9: error: expected an expression, found `;`\n\
             2 | let b = ;\n  |         ^\n  note: allowed here: a value\n"
        );
    }
}
