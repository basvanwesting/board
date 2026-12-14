//! Single-line command input and IDs from the historical list files.

use std::fmt;
use std::str::FromStr;

use crate::id::ListKind;

/// Reads an item ID at column 0 in a historical list line, with or without
/// the title. Only a space separates the ID from the title.
pub(crate) fn parse_line(kind: ListKind, content: &[u8]) -> Option<u32> {
    let text = content.strip_prefix(b"- ")?;
    let end = text
        .iter()
        .position(|byte| *byte == b' ')
        .unwrap_or(text.len());
    kind.parse_id(&text[..end])
}

/// One line of text from the command line, for an item's title, check or
/// group: trimmed, not empty, without a line break.
///
/// A line break would end a header value or the title line, and the rest
/// would be the body. Trimmed, because blanks at the ends carry nothing and
/// a trailing one would defeat the rule that joins a chore's title and its
/// check on its line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line(String);

impl Line {
    pub fn new(text: &str) -> Result<Line, InvalidLine> {
        let text = text.trim();
        if text.is_empty() {
            Err(InvalidLine::Empty)
        } else if text.contains(['\n', '\r']) {
            Err(InvalidLine::LineBreak)
        } else {
            Ok(Line(text.to_owned()))
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for Line {
    type Err = InvalidLine;

    fn from_str(s: &str) -> Result<Line, InvalidLine> {
        Line::new(s)
    }
}

impl fmt::Display for Line {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InvalidLine {
    Empty,
    LineBreak,
}

impl fmt::Display for InvalidLine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            InvalidLine::Empty => "the text is empty",
            InvalidLine::LineBreak => {
                "the text has a line break; it is one line (an item's body is given with `--body`)"
            }
        })
    }
}

impl std::error::Error for InvalidLine {}

/// Why an id does not name exactly one record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FindError {
    Missing,
    /// On this many records (two or more).
    Duplicate(usize),
}

/// The list holds or once held the id `u32::MAX`: there is no next id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IdsExhausted;

#[cfg(test)]
mod tests {
    use super::*;

    const CHORES: ListKind = ListKind::Chores;
    const BACKLOG: ListKind = ListKind::Backlog;

    fn line(text: &str) -> Line {
        Line::new(text).unwrap()
    }

    #[test]
    fn items_with_an_id() {
        assert_eq!(parse_line(CHORES, b"- c12 Do it"), Some(12));
        assert_eq!(parse_line(CHORES, b"- c12"), Some(12));
        assert_eq!(parse_line(CHORES, b"- c12 "), Some(12));
        assert_eq!(parse_line(BACKLOG, b"- b41 Later"), Some(41));
        assert_eq!(parse_line(CHORES, b"- c4294967295 x"), Some(u32::MAX));
    }

    #[test]
    fn items_without_an_id() {
        for content in [
            "- Do it",
            "- c012 leading zero",
            "- c0 zero",
            "- b41 the other list's id",
            "- c4294967296 overflow",
            "- c12: punctuation is part of the word",
            "- c12\ttab is no separator",
            "-  c12 two spaces",
            "- C12 upper case",
        ] {
            assert_eq!(parse_line(CHORES, content.as_bytes()), None, "{content}");
        }
    }

    #[test]
    fn headings_and_text() {
        for content in [
            "## Home",
            "",
            "   ",
            "- ",
            "-   ",
            "-",
            "-c12 no space",
            " - c12 indented",
            "\t- c12 indented",
            "  continuation",
            "* c12 other bullet",
            "##",
            "## ",
            "##Home",
            "# Title",
            "### Sub",
            " ## indented",
            "free text",
        ] {
            assert_eq!(parse_line(CHORES, content.as_bytes()), None, "{content:?}");
        }
    }

    #[test]
    fn a_line_of_input_is_trimmed_and_single() {
        assert_eq!(line("  Do it \t").as_str(), "Do it");
        assert_eq!(Line::new(""), Err(InvalidLine::Empty));
        assert_eq!(Line::new(" \n "), Err(InvalidLine::Empty));
        assert_eq!(Line::new("a\nb"), Err(InvalidLine::LineBreak));
        assert_eq!(Line::new("a\rb"), Err(InvalidLine::LineBreak));
    }
}
