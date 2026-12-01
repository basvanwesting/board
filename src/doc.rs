//! A document the tool writes entries into: header lines, then Markdown in
//! `## ` sections. A brief is one, and so is a talk: one reading of their
//! sections and one writer of their `### <time>` entries, so a question in
//! a brief and a turn in a talk are kept the same way.

use std::fmt;
use std::str::FromStr;

use crate::brief::Stamp;
use crate::header::Header;
use crate::raw;

/// A file of header lines and a Markdown body, lossless: writing it back
/// gives the bytes that were read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Doc {
    /// The leading run of header lines ([`Header`], shared with the chores'
    /// and backlog items' files).
    pub(crate) header: Header,
    /// Everything after the header, untouched.
    pub(crate) body: Vec<u8>,
}

/// The section that runs to the end of the file, whatever lines it holds.
pub(crate) const REPORT: &str = "Report";

/// A `## Name` section of a document's body: the lines after its heading,
/// up to the next section's heading or the end of the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Section<'a> {
    /// The heading's text after `## `, trimmed.
    pub name: &'a [u8],
    /// The section's lines, raw, without the heading line.
    pub text: &'a [u8],
}

impl Section<'_> {
    /// Names are matched ignoring ASCII case: `## Out of Scope` is the
    /// section `Out of scope`, as a reader takes it.
    pub fn is_named(&self, name: &str) -> bool {
        self.name.eq_ignore_ascii_case(name.as_bytes())
    }

    /// Whether a line of the section is not blank.
    pub fn has_text(&self) -> bool {
        raw::lines(self.text).any(|line| !raw::is_blank(raw::content(line)))
    }
}

/// Where a section is in a document's body.
#[derive(Debug, Clone)]
pub(crate) struct Span {
    /// Where its heading line starts.
    pub(crate) heading: usize,
    /// What follows `## ` on the heading line, untrimmed.
    name: std::ops::Range<usize>,
    /// Its lines after the heading line.
    pub(crate) text: std::ops::Range<usize>,
}

impl Span {
    fn name<'a>(&self, body: &'a [u8]) -> &'a [u8] {
        body[self.name.clone()].trim_ascii()
    }

    fn is_named(&self, body: &[u8], name: &str) -> bool {
        self.name(body).eq_ignore_ascii_case(name.as_bytes())
    }
}

/// What a line of a document's body is to its sections: the one reading of
/// a line, for the sections of a document and for text a command puts into
/// one.
pub(crate) enum BodyLine {
    /// A line whose first non-blank characters are ```` ``` ````: it opens
    /// or closes a code fence.
    Fence,
    /// A line that starts with `## `: a heading when it is outside a fence.
    Heading,
    Other,
}

impl BodyLine {
    pub(crate) fn of(content: &[u8]) -> BodyLine {
        if content.trim_ascii_start().starts_with(b"```") {
            BodyLine::Fence
        } else if content.starts_with(b"## ") {
            BodyLine::Heading
        } else {
            BodyLine::Other
        }
    }
}

/// Text a command writes into a document: a question, an amendment, a
/// report, a turn of a talk. Not blank; blank lines before it and blanks at
/// its end are dropped, as they would only push it away from its heading
/// and the next one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Text(Vec<u8>);

/// Text that is blank or empty.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EmptyText;

impl fmt::Display for EmptyText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the text is empty")
    }
}

impl std::error::Error for EmptyText {}

impl Text {
    pub fn new(bytes: &[u8]) -> Result<Text, EmptyText> {
        let start = raw::lines(bytes)
            .take_while(|line| raw::is_blank(raw::content(line)))
            .map(<[u8]>::len)
            .sum::<usize>();
        let text = bytes[start..].trim_ascii_end();
        if text.is_empty() {
            Err(EmptyText)
        } else {
            Ok(Text(text.to_vec()))
        }
    }

    /// Without a terminator at the end.
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}

impl FromStr for Text {
    type Err = EmptyText;

    fn from_str(s: &str) -> Result<Text, EmptyText> {
        Text::new(s.as_bytes())
    }
}

/// Text that stays in the section it is appended to: a question, an
/// amendment or a turn of a talk, which other sections may follow.
///
/// A `## ` line outside a code fence would be read as the heading of a
/// section of its own, and a fence the text opens and does not close would
/// make every heading after it quoted text: either way the sections after
/// the entry would change. A report is plain [`Text`]: it is the last
/// section, by construction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryText(Text);

/// Why a text would not stay in its section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SplitsSection {
    /// The `## ` line, as it is in the text.
    Heading(String),
    OpenFence,
}

impl fmt::Display for SplitsSection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SplitsSection::Heading(line) => write!(
                f,
                "the line `{}` outside a code fence would start a section of its own; \
                 use `###` for a heading",
                line.escape_debug()
            ),
            SplitsSection::OpenFence => f.write_str(
                "a code fence is opened and not closed, which would make the sections after it \
                 quoted text",
            ),
        }
    }
}

impl std::error::Error for SplitsSection {}

impl EntryText {
    pub fn new(text: Text) -> Result<EntryText, SplitsSection> {
        let mut fenced = false;
        for line in raw::lines(text.as_bytes()) {
            let content = raw::content(line);
            match BodyLine::of(content) {
                BodyLine::Fence => fenced = !fenced,
                BodyLine::Heading if !fenced => {
                    return Err(SplitsSection::Heading(
                        String::from_utf8_lossy(content).into_owned(),
                    ));
                }
                BodyLine::Heading | BodyLine::Other => {}
            }
        }
        if fenced {
            return Err(SplitsSection::OpenFence);
        }
        Ok(EntryText(text))
    }

    pub(crate) fn as_bytes(&self) -> &[u8] {
        self.0.as_bytes()
    }
}

impl Doc {
    /// Never fails: a file without header lines is all body.
    pub(crate) fn parse(bytes: &[u8]) -> Doc {
        let (header, body) = Header::split(bytes);
        Doc {
            header,
            body: body.to_vec(),
        }
    }

    pub(crate) fn to_bytes(&self) -> Vec<u8> {
        [self.header.to_bytes().as_slice(), &self.body].concat()
    }

    /// The `## ` sections of the body, in file order.
    ///
    /// A heading is a line that starts with `## ` outside a code fence (see
    /// [`BodyLine`]): a document quotes markdown, and a heading in a quoted
    /// block is not the document's. `## Report` runs to the end of the
    /// file, so a report may hold `## ` lines of its own; the tool keeps it
    /// last.
    pub(crate) fn sections(&self) -> Vec<Section<'_>> {
        let body = self.body.as_slice();
        self.spans()
            .into_iter()
            .map(|span| Section {
                name: span.name(body),
                text: &body[span.text],
            })
            .collect()
    }

    /// Where each section is in the body.
    pub(crate) fn spans(&self) -> Vec<Span> {
        let mut spans = Vec::new();
        // The open section, its text running to the end so far.
        let mut open: Option<Span> = None;
        let mut fenced = false;
        let mut at = 0;
        for line in raw::lines(&self.body) {
            let start = at;
            at += line.len();
            let content = raw::content(line);
            match BodyLine::of(content) {
                BodyLine::Fence => {
                    fenced = !fenced;
                    continue;
                }
                BodyLine::Heading if !fenced => {}
                BodyLine::Heading | BodyLine::Other => continue,
            }
            if let Some(mut span) = open.take() {
                span.text.end = start;
                spans.push(span);
            }
            let span = Span {
                heading: start,
                name: start + "## ".len()..start + content.len(),
                text: at..at,
            };
            let is_report = span.is_named(&self.body, REPORT);
            open = Some(span);
            if is_report {
                break;
            }
        }
        if let Some(mut span) = open {
            span.text.end = self.body.len();
            spans.push(span);
        }
        spans
    }

    /// The terminator a line the tool adds gets: the one of the file's first
    /// line, as for an item's file.
    pub(crate) fn terminator(&self) -> &'static [u8] {
        let first = self
            .header
            .first_line()
            .or_else(|| raw::lines(&self.body).next());
        raw::terminator_of(first)
    }

    /// Gives the file's last line a terminator when it has none, so a line
    /// can follow it.
    pub(crate) fn terminate_last_line(&mut self, terminator: &[u8]) {
        let last = if self.body.is_empty() {
            self.header.last_line_mut()
        } else {
            Some(&mut self.body)
        };
        if let Some(last) = last
            && !last.ends_with(b"\n")
        {
            last.extend_from_slice(terminator);
        }
    }

    /// Appends `### <now>` (with ` <speaker>` after the time when given), a
    /// blank line and the text at the end of the section `name` (a
    /// question, an amendment, a turn of a talk), and makes the section
    /// when the document has none: before `## Report`, which runs to the
    /// end of the file, else at the end. Every other section keeps its
    /// bytes, but for a terminator on a last line that had none.
    ///
    /// An entry is set off by a blank line from what comes before it in its
    /// section and from a heading after it; a new section's heading follows
    /// the line before it directly, as a blank line there would be the text
    /// of the section above.
    ///
    /// A document whose own text leaves a code fence open to the end of the
    /// file gets the entry inside that fence, where no heading is read: the
    /// text is kept, the section is not found again. Not refused: `block`
    /// is the worker's way out, and the fence is the planner's to close.
    ///
    /// The speaker is a word after the time, not a line of the text (a
    /// talk's turns once read `owner, <date>:` typed by hand): the tool
    /// writes it, so every turn names who spoke the same way.
    pub(crate) fn append_entry(
        &mut self,
        name: &str,
        now: Stamp,
        speaker: Option<&str>,
        text: &EntryText,
    ) {
        let terminator = self.terminator();
        let spans = self.spans();
        let target = spans
            .iter()
            .find(|span| span.is_named(&self.body, name))
            .cloned();
        let report = spans.iter().find(|span| span.is_named(&self.body, REPORT));
        let mut insert = Vec::new();
        let mut at = match &target {
            Some(span) => span.text.end,
            None => report.map_or(self.body.len(), |span| span.heading),
        };
        if at == self.body.len() {
            self.terminate_last_line(terminator);
            at = self.body.len();
        }
        if target.is_none() {
            insert.extend_from_slice(format!("## {name}").as_bytes());
            insert.extend_from_slice(terminator);
        }
        // The line before the entry: the section's last, or its heading.
        let before = match &target {
            Some(span) if !span.text.is_empty() => {
                raw::lines(&self.body[span.text.start..at]).last()
            }
            Some(span) => Some(&self.body[span.heading..span.text.start]),
            None => None,
        };
        if before.is_none_or(|line| !raw::is_blank(raw::content(line))) {
            insert.extend_from_slice(terminator);
        }
        let heading = match speaker {
            Some(speaker) => format!("### {now} {speaker}"),
            None => format!("### {now}"),
        };
        insert.extend_from_slice(heading.as_bytes());
        insert.extend_from_slice(terminator);
        insert.extend_from_slice(terminator);
        insert.extend_from_slice(text.as_bytes());
        insert.extend_from_slice(terminator);
        if at < self.body.len() {
            insert.extend_from_slice(terminator);
        }
        self.body.splice(at..at, insert);
    }

    /// Makes the text the whole of `## Report`, which is added at the end of
    /// the file when the document has none. A report runs to the end of the
    /// file, so it may hold `## ` lines of its own.
    pub(crate) fn set_report(&mut self, text: &Text) {
        let terminator = self.terminator();
        let report = self
            .spans()
            .into_iter()
            .find(|span| span.is_named(&self.body, REPORT));
        let from = match report {
            // A heading that ends the file without a terminator.
            Some(span) if span.text.is_empty() && !self.body.ends_with(b"\n") => {
                self.body.extend_from_slice(terminator);
                self.body.len()
            }
            Some(span) => span.text.start,
            None => {
                self.terminate_last_line(terminator);
                self.body
                    .extend_from_slice(format!("## {REPORT}").as_bytes());
                self.body.extend_from_slice(terminator);
                self.body.len()
            }
        };
        self.body.truncate(from);
        self.body.extend_from_slice(text.as_bytes());
        self.body.extend_from_slice(terminator);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utf8(bytes: &[u8]) -> &str {
        str::from_utf8(bytes).unwrap()
    }

    #[test]
    fn text_is_what_is_not_blank() {
        let text = |bytes: &[u8]| Text::new(bytes).map(|text| utf8(text.as_bytes()).to_owned());
        assert_eq!(text(b"q"), Ok("q".to_owned()));
        assert_eq!(
            text(b" \n\r\n  first\n\n  second \n\n"),
            Ok("  first\n\n  second".to_owned())
        );
        assert_eq!(text(b""), Err(EmptyText));
        assert_eq!(text(b" \n\t\r\n"), Err(EmptyText));
    }

    #[test]
    fn an_entry_may_not_start_a_section_or_leave_a_fence_open() {
        let check = |text: &str| EntryText::new(text.parse().unwrap()).map(drop);
        for fits in [
            "plain",
            "### Sub\nx",
            " ## indented",
            "##tight",
            "```\n## quoted\n```",
            "  ```md\n## quoted\n```\n```\n## \n```",
        ] {
            assert_eq!(check(fits), Ok(()), "{fits}");
        }
        assert_eq!(
            check("x\n## Design\ny"),
            Err(SplitsSection::Heading("## Design".to_owned()))
        );
        assert_eq!(
            check("```\n```\n## \nx"),
            Err(SplitsSection::Heading("## ".to_owned()))
        );
        assert_eq!(check("```\n## quoted"), Err(SplitsSection::OpenFence));
        assert_eq!(
            check("a\r\n## B\r\n").unwrap_err().to_string(),
            "the line `## B` outside a code fence would start a section of its own; \
             use `###` for a heading"
        );
    }

    #[test]
    fn an_entry_names_its_speaker_after_the_time() {
        let now: Stamp = "2026-12-01T10:00:00Z".parse().unwrap();
        let text = EntryText::new("Why?".parse().unwrap()).unwrap();
        let mut doc = Doc::parse(b"id: t1\n\n# T\n\n## Talk\n");
        doc.append_entry("Talk", now, Some("planner"), &text);
        doc.append_entry("Talk", now, None, &text);
        assert_eq!(
            utf8(&doc.to_bytes()),
            "id: t1\n\n# T\n\n## Talk\n\n### 2026-12-01T10:00:00Z planner\n\nWhy?\n\n\
             ### 2026-12-01T10:00:00Z\n\nWhy?\n"
        );
    }
}
