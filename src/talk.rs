//! A talk: a feature under discussion between the owner and the planner,
//! a kind of item of its own (owner, 2026-12-01: "a talk is a talk with its
//! own state machine, not a brief"), with a status flow so a waiting
//! question is not lost ("now we loose discussions sometimes").
//!
//! ```text
//! <project>/talks/t7.md               open: discussing or asked
//! <project>/talks/done/t7.md          filed
//!
//! id: t7
//! status: asked
//! from: 128                           optional: the brief or backlog item asked about
//! created: 2026-12-01T10:17:41Z
//! asked: 2026-12-01T10:20:00Z         since when it waits on the owner
//! filed: …                            once filed
//!
//! # <title>
//!
//! ## Talk
//!
//! ### 2026-12-01T10:17:41Z owner
//!
//! <the owner's words>
//!
//! ### 2026-12-01T10:20:00Z planner
//!
//! <the planner's question>
//!
//! ### 2026-12-01T11:00:00Z filed
//!
//! <what became of it>
//! ```
//!
//! Named by its id only, as a chore is: a talk's title follows the talk,
//! and a slug would rename the file at every retitle. A talk never becomes
//! a brief: it ends by being filed, and what it yielded is new briefs or a
//! backlog item (owner, 2026-12-01: "I'm fine with retiring the talk itself
//! into new briefs"). Filed, it stays a closed record in `talks/done/`, as
//! a brief does ("I would just use filed, exactly like briefs").
//!
//! A talk starts from the owner's words, or, with `from:`, from the
//! planner's question about a brief's report or a backlog item (owner,
//! 2026-12-02: a question asked only in the conversation "is typically how
//! we loose things"). Then the question is its first entry and it starts
//! asked. No third author: the report or the item stays the record of what
//! is asked about, and `from:` points at it.

use std::fmt;
use std::str::FromStr;

use crate::brief::{BadStatus, Stamp};
use crate::doc::{BodyLine, Doc, EntryText};
use crate::id::{TalkFrom, TalkId};
use crate::list::Line;
use crate::project::{BoardPath, ProjectName};
use crate::raw;

/// A talk's status. Its own type, not the brief's: the two flows share no
/// move, and a brief's status in a talk (or the other way) would compile
/// otherwise.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TalkStatus {
    /// The planner works on it, or waits on nothing the owner owes.
    Discussing,
    /// The planner asked the owner; the talk waits on the owner's answer.
    Asked,
    /// Concluded: in `talks/done/`, a closed record.
    Filed,
}

impl TalkStatus {
    pub const ALL: [TalkStatus; 3] = [TalkStatus::Discussing, TalkStatus::Asked, TalkStatus::Filed];

    /// The word in the `status:` line, and the key of the status' stamp.
    pub const fn as_str(self) -> &'static str {
        match self {
            TalkStatus::Discussing => "discussing",
            TalkStatus::Asked => "asked",
            TalkStatus::Filed => "filed",
        }
    }
}

impl fmt::Display for TalkStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for TalkStatus {
    type Err = UnknownTalkStatus;

    fn from_str(s: &str) -> Result<TalkStatus, UnknownTalkStatus> {
        TalkStatus::ALL
            .into_iter()
            .find(|status| status.as_str() == s)
            .ok_or_else(|| UnknownTalkStatus(s.to_owned()))
    }
}

/// A word that is no talk status.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownTalkStatus(pub String);

impl fmt::Display for UnknownTalkStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let known = TalkStatus::ALL.map(TalkStatus::as_str).join(", ");
        write!(f, "`{}` is not a talk status ({known})", self.0)
    }
}

impl std::error::Error for UnknownTalkStatus {}

/// The moves a command can make on a talk's status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TalkTransition {
    /// `ask`: the planner's question.
    Ask,
    /// `amend`: the owner's words.
    Answer,
    /// `file`: what became of it.
    File,
}

impl TalkTransition {
    pub const ALL: [TalkTransition; 3] = [
        TalkTransition::Ask,
        TalkTransition::Answer,
        TalkTransition::File,
    ];

    /// The status after this move, `None` when it is not allowed from
    /// `from`.
    ///
    /// The whole state machine is this one match, and it has no `_` arm, as
    /// the brief's: a new status or move does not compile until its place
    /// here is decided. An answer to a talk not asked keeps it discussing:
    /// the owner may add to a talk at any time. Nothing leaves filed: a
    /// filed talk is a closed record.
    pub const fn apply(self, from: TalkStatus) -> Option<TalkStatus> {
        use TalkStatus::{Asked, Discussing, Filed};
        use TalkTransition::{Answer, Ask, File};
        match (self, from) {
            (Ask, Discussing | Asked) => Some(Asked),
            (Answer, Asked | Discussing) => Some(Discussing),
            (File, Discussing | Asked) => Some(Filed),
            (Ask | Answer | File, Filed) => None,
        }
    }

    /// Whether the move from `from` stamps the key named after the new
    /// status. A second ask in a row does not: `asked:` says since when the
    /// talk waits on the owner, and a question added to one waiting already
    /// does not make the wait shorter. An answer stamps nothing: the entry
    /// heading has its time.
    const fn stamps(self, from: TalkStatus) -> bool {
        match (self, from) {
            (TalkTransition::Ask, TalkStatus::Discussing) | (TalkTransition::File, _) => true,
            (TalkTransition::Ask, TalkStatus::Asked | TalkStatus::Filed)
            | (TalkTransition::Answer, _) => false,
        }
    }
}

/// Who an entry of a talk is from: the word after the time in its heading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Speaker {
    /// `add talk` and `amend`.
    Owner,
    /// `ask`, and `add talk --from`.
    Planner,
    /// `file`: what became of the talk, the last entry.
    Filed,
}

impl Speaker {
    pub const fn as_str(self) -> &'static str {
        match self {
            Speaker::Owner => "owner",
            Speaker::Planner => "planner",
            Speaker::Filed => "filed",
        }
    }
}

/// The one section of a talk, its entries in the order they came.
const TALK: &str = "Talk";

/// A talk's file, lossless: written back unchanged it gives the bytes read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Talk {
    doc: Doc,
}

impl Talk {
    /// A new talk's file: `id`, its status, `created`, the title, and
    /// `## Talk` with `words` as its first entry. Without `from`, the
    /// owner's words, `discussing`. With it, the planner's question about
    /// that brief or backlog item: `from:`, and `asked` with `asked:` at
    /// creation, as a move to asked stamps it, so its wait counts from then.
    pub(crate) fn new(
        id: TalkId,
        created: Stamp,
        title: &Line,
        words: &EntryText,
        from: Option<TalkFrom>,
    ) -> Talk {
        let (status, speaker, from, asked) = match from {
            None => (
                TalkStatus::Discussing,
                Speaker::Owner,
                String::new(),
                String::new(),
            ),
            Some(from) => (
                TalkStatus::Asked,
                Speaker::Planner,
                format!("from: {from}\n"),
                format!("asked: {created}\n"),
            ),
        };
        let mut doc = Doc::parse(
            format!(
                "id: {id}\nstatus: {status}\n{from}created: {created}\n{asked}\n# {}\n\n## {TALK}\n",
                title.as_str()
            )
            .as_bytes(),
        );
        doc.append_entry(TALK, created, Some(speaker.as_str()), words);
        Talk { doc }
    }

    /// Never fails: what a file lacks is lint's to report.
    pub fn parse(bytes: &[u8]) -> Talk {
        Talk {
            doc: Doc::parse(bytes),
        }
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        self.doc.to_bytes()
    }

    /// The trimmed value of the first header line with this key.
    pub fn get(&self, key: &str) -> Option<&[u8]> {
        self.doc.header.get(key)
    }

    /// The status the header states.
    pub fn status(&self) -> Result<TalkStatus, BadStatus> {
        let value = self.get("status").ok_or(BadStatus::Missing)?;
        str::from_utf8(value)
            .ok()
            .and_then(|word| word.parse().ok())
            .ok_or_else(|| BadStatus::Unknown(String::from_utf8_lossy(value).into_owned()))
    }

    /// The brief or backlog item the talk asks about, `from:` as written;
    /// `None` without one, or empty.
    pub fn from(&self) -> Option<&[u8]> {
        self.get("from").filter(|from| !from.is_empty())
    }

    /// Since when the talk waits on the owner: `asked:`, when readable.
    pub fn asked(&self) -> Option<Stamp> {
        str::from_utf8(self.get("asked")?).ok()?.parse().ok()
    }

    /// Where the `# ` title line is in the body: the first line that starts
    /// with `# ` before the first section, outside a fence.
    fn title_line(&self) -> Option<std::ops::Range<usize>> {
        let end = self
            .doc
            .spans()
            .first()
            .map_or(self.doc.body.len(), |span| span.heading);
        let mut at = 0;
        let mut fenced = false;
        for line in raw::lines(&self.doc.body[..end]) {
            let start = at;
            at += line.len();
            let content = raw::content(line);
            match BodyLine::of(content) {
                BodyLine::Fence => fenced = !fenced,
                BodyLine::Heading | BodyLine::Other if fenced => {}
                BodyLine::Heading | BodyLine::Other => {
                    if content.starts_with(b"# ") {
                        return Some(start..at);
                    }
                }
            }
        }
        None
    }

    /// The title, after `# `, trimmed; `None` for a file without a title
    /// line.
    pub fn title(&self) -> Option<&[u8]> {
        let line = raw::content(&self.doc.body[self.title_line()?]);
        Some(line["# ".len()..].trim_ascii())
    }

    /// Puts `title` in the title line, which keeps its terminator; a talk
    /// without one (a hand edit) gets one at the start of its body, after
    /// its blank lines.
    pub(crate) fn set_title(&mut self, title: &Line) {
        let terminator = self.doc.terminator();
        match self.title_line() {
            Some(range) => {
                let (_, own) = raw::split_terminator(&self.doc.body[range.clone()]);
                let line = [b"# ", title.as_str().as_bytes(), own].concat();
                self.doc.body.splice(range, line);
            }
            None => {
                self.doc.terminate_last_line(terminator);
                let at = raw::lines(&self.doc.body)
                    .take_while(|line| raw::is_blank(raw::content(line)))
                    .map(<[u8]>::len)
                    .sum::<usize>();
                let mut line = [b"# ", title.as_str().as_bytes(), terminator].concat();
                if self.doc.body.len() > at {
                    line.extend_from_slice(terminator);
                }
                self.doc.body.splice(at..at, line);
            }
        }
    }

    /// Appends an entry of `speaker` to `## Talk`.
    pub(crate) fn append(&mut self, speaker: Speaker, now: Stamp, text: &EntryText) {
        self.doc
            .append_entry(TALK, now, Some(speaker.as_str()), text);
    }

    /// The move from `from`, which the place of the file may decide over
    /// what the header says ([`TalkFile::transition`]): rewrites `status:`
    /// and stamps the key named after the new status when the move does.
    fn transition_from(&mut self, from: TalkStatus, transition: TalkTransition, now: Stamp) {
        let Some(to) = transition.apply(from) else {
            return;
        };
        self.doc.header.set("status", to.as_str());
        if transition.stamps(from) {
            self.doc.header.set(to.as_str(), &now.to_string());
        }
    }
}

/// Where a talk's file sits below `talks/`. The place decides `filed`
/// whatever the header says, as for a brief in `briefs/done/`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TalkPlace {
    /// `talks/`.
    Open,
    /// `talks/done/`.
    Done,
}

impl TalkPlace {
    /// The folder below `talks/`, with its slash; empty for `talks/`.
    pub fn dir(self) -> &'static str {
        match self {
            TalkPlace::Open => "",
            TalkPlace::Done => "done/",
        }
    }
}

/// One talk file of a project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TalkFile {
    pub id: TalkId,
    pub place: TalkPlace,
    pub talk: Talk,
}

/// A move that was not made; the talk is unchanged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TalkMoveError {
    BadStatus(BadStatus),
    /// The move is not allowed from this status.
    NotFrom(TalkStatus),
}

impl TalkFile {
    /// The talk's status on the board: a talk in `talks/done/` is filed
    /// whatever its header says, and `filed` in the header of one in
    /// `talks/` is no status, as for a brief ([`crate::project::BriefFile::status`]).
    pub fn status(&self) -> Result<TalkStatus, BadStatus> {
        match self.place {
            TalkPlace::Done => return Ok(TalkStatus::Filed),
            TalkPlace::Open => {}
        }
        match self.talk.status()? {
            TalkStatus::Filed => Err(BadStatus::Unknown(TalkStatus::Filed.as_str().to_owned())),
            status @ (TalkStatus::Discussing | TalkStatus::Asked) => Ok(status),
        }
    }

    /// Makes the move from the talk's status on the board; filing moves the
    /// file to `talks/done/` in the same step, as `filed` in `talks/` is no
    /// status. A move that is not allowed changes nothing.
    pub fn transition(
        &mut self,
        transition: TalkTransition,
        now: Stamp,
    ) -> Result<TalkStatus, TalkMoveError> {
        let from = self.status().map_err(TalkMoveError::BadStatus)?;
        let to = transition.apply(from).ok_or(TalkMoveError::NotFrom(from))?;
        self.talk.transition_from(from, transition, now);
        self.place = match to {
            TalkStatus::Filed => TalkPlace::Done,
            TalkStatus::Discussing | TalkStatus::Asked => TalkPlace::Open,
        };
        Ok(to)
    }

    pub fn path(&self, project: &ProjectName) -> BoardPath {
        BoardPath::Talk {
            project: project.clone(),
            id: self.id,
            place: self.place,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stamp(text: &str) -> Stamp {
        text.parse().unwrap()
    }

    fn entry(text: &str) -> EntryText {
        EntryText::new(text.parse().unwrap()).unwrap()
    }

    fn utf8(bytes: &[u8]) -> &str {
        str::from_utf8(bytes).unwrap()
    }

    #[test]
    fn a_status_reads_back_as_printed() {
        for status in TalkStatus::ALL {
            assert_eq!(status.to_string().parse(), Ok(status));
        }
        assert_eq!(
            "queued".parse::<TalkStatus>().unwrap_err().to_string(),
            "`queued` is not a talk status (discussing, asked, filed)"
        );
    }

    /// The lists of variants are complete: these matches stop compiling
    /// when a variant is added, and the table below has a row and a column
    /// per entry of the lists.
    #[test]
    fn the_lists_of_variants_are_complete() {
        for (index, status) in TalkStatus::ALL.into_iter().enumerate() {
            let expected = match status {
                TalkStatus::Discussing => 0,
                TalkStatus::Asked => 1,
                TalkStatus::Filed => 2,
            };
            assert_eq!(index, expected);
        }
        for (index, transition) in TalkTransition::ALL.into_iter().enumerate() {
            let expected = match transition {
                TalkTransition::Ask => 0,
                TalkTransition::Answer => 1,
                TalkTransition::File => 2,
            };
            assert_eq!(index, expected);
        }
    }

    #[test]
    fn the_transition_table() {
        use TalkStatus::{Asked, Discussing, Filed};
        const NO: Option<TalkStatus> = None;
        #[rustfmt::skip]
        let table: [(TalkTransition, [Option<TalkStatus>; 3]); 3] = [
            // from:                   discussing        asked             filed
            (TalkTransition::Ask,    [Some(Asked),      Some(Asked),      NO]),
            (TalkTransition::Answer, [Some(Discussing), Some(Discussing), NO]),
            (TalkTransition::File,   [Some(Filed),      Some(Filed),      NO]),
        ];
        assert_eq!(table.map(|(transition, _)| transition), TalkTransition::ALL);
        for (transition, row) in table {
            for (from, expected) in TalkStatus::ALL.into_iter().zip(row) {
                assert_eq!(
                    transition.apply(from),
                    expected,
                    "{transition:?} from {from}"
                );
            }
        }
    }

    #[test]
    fn nothing_leaves_filed_and_every_talk_can_be_filed() {
        for transition in TalkTransition::ALL {
            assert_eq!(transition.apply(TalkStatus::Filed), None, "{transition:?}");
        }
        for status in [TalkStatus::Discussing, TalkStatus::Asked] {
            assert_eq!(TalkTransition::File.apply(status), Some(TalkStatus::Filed));
        }
    }

    fn open(talk: Talk) -> TalkFile {
        TalkFile {
            id: TalkId::new(7).unwrap(),
            place: TalkPlace::Open,
            talk,
        }
    }

    /// The walk the brief names, byte for byte after every step, with
    /// distinct stamps: `asked:` is the first ask of a run of asks, set
    /// anew by an ask after an answer.
    #[test]
    fn a_talk_walks_from_the_owner_s_words_to_filed() {
        let title = Line::new("Dark mode").unwrap();
        let id = TalkId::new(7).unwrap();
        let mut file = open(Talk::new(
            id,
            stamp("2026-12-01T10:00:00Z"),
            &title,
            &entry("I want dark mode."),
            None,
        ));
        let mut expected = "id: t7\nstatus: discussing\ncreated: 2026-12-01T10:00:00Z\n\n\
                            # Dark mode\n\n## Talk\n\n\
                            ### 2026-12-01T10:00:00Z owner\n\nI want dark mode.\n"
            .to_owned();
        assert_eq!(utf8(&file.talk.to_bytes()), expected);

        let mut step = |speaker, transition, now: &str, text: &str| {
            file.talk.append(speaker, stamp(now), &entry(text));
            file.transition(transition, stamp(now)).unwrap();
            utf8(&file.talk.to_bytes()).to_owned()
        };
        let header = |status: &str, asked: Option<&str>, filed: Option<&str>| {
            let mut header = format!("id: t7\nstatus: {status}\ncreated: 2026-12-01T10:00:00Z\n");
            if let Some(asked) = asked {
                header.push_str(&format!("asked: {asked}\n"));
            }
            if let Some(filed) = filed {
                header.push_str(&format!("filed: {filed}\n"));
            }
            header
        };
        let mut turns = expected.split_off(expected.find("\n# ").unwrap());
        let mut walk = |turn: &str, status: &str, asked, filed, got: String| {
            turns.push_str(turn);
            assert_eq!(got, format!("{}{turns}", header(status, asked, filed)));
        };
        let got = step(
            Speaker::Planner,
            TalkTransition::Ask,
            "2026-12-01T10:01:00Z",
            "Light too?",
        );
        let first = Some("2026-12-01T10:01:00Z");
        walk(
            "\n### 2026-12-01T10:01:00Z planner\n\nLight too?\n",
            "asked",
            first,
            None,
            got,
        );
        let got = step(
            Speaker::Owner,
            TalkTransition::Answer,
            "2026-12-01T10:02:00Z",
            "Yes.",
        );
        walk(
            "\n### 2026-12-01T10:02:00Z owner\n\nYes.\n",
            "discussing",
            first,
            None,
            got,
        );
        let got = step(
            Speaker::Planner,
            TalkTransition::Ask,
            "2026-12-01T10:03:00Z",
            "Which key?",
        );
        let second = Some("2026-12-01T10:03:00Z");
        walk(
            "\n### 2026-12-01T10:03:00Z planner\n\nWhich key?\n",
            "asked",
            second,
            None,
            got,
        );
        // A second ask in a row leaves `asked:` as it was.
        let got = step(
            Speaker::Planner,
            TalkTransition::Ask,
            "2026-12-01T10:04:00Z",
            "Or a setting?",
        );
        walk(
            "\n### 2026-12-01T10:04:00Z planner\n\nOr a setting?\n",
            "asked",
            second,
            None,
            got,
        );
        let got = step(
            Speaker::Owner,
            TalkTransition::Answer,
            "2026-12-01T10:05:00Z",
            "A key.",
        );
        walk(
            "\n### 2026-12-01T10:05:00Z owner\n\nA key.\n",
            "discussing",
            second,
            None,
            got,
        );
        let got = step(
            Speaker::Filed,
            TalkTransition::File,
            "2026-12-01T10:06:00Z",
            "became 40",
        );
        walk(
            "\n### 2026-12-01T10:06:00Z filed\n\nbecame 40\n",
            "filed",
            second,
            Some("2026-12-01T10:06:00Z"),
            got,
        );
        assert_eq!(file.place, TalkPlace::Done);
        assert_eq!(file.status(), Ok(TalkStatus::Filed));
    }

    #[test]
    fn a_move_not_allowed_changes_nothing() {
        let bytes = b"id: t7\nstatus: discussing\n\n# T\n";
        let mut filed = TalkFile {
            id: TalkId::new(7).unwrap(),
            place: TalkPlace::Done,
            talk: Talk::parse(bytes),
        };
        for transition in TalkTransition::ALL {
            assert_eq!(
                filed.transition(transition, stamp("2026-12-01T10:00:00Z")),
                Err(TalkMoveError::NotFrom(TalkStatus::Filed))
            );
        }
        assert_eq!(filed.talk.to_bytes(), bytes);
        // `filed` in the header of an open talk is no status.
        let mut odd = open(Talk::parse(b"status: filed\n"));
        assert_eq!(
            odd.transition(TalkTransition::Ask, stamp("2026-12-01T10:00:00Z")),
            Err(TalkMoveError::BadStatus(BadStatus::Unknown("filed".into())))
        );
        assert_eq!(odd.talk.to_bytes(), b"status: filed\n");
    }

    #[test]
    fn the_title_is_the_first_hash_line_before_the_talk() {
        let talk = Talk::parse(b"id: t1\n\n```\n# quoted\n```\n#  Real \n\n## Talk\n# late\n");
        assert_eq!(talk.title(), Some(&b"Real"[..]));
        assert_eq!(Talk::parse(b"id: t1\n\n## Talk\n# late\n").title(), None);
    }

    #[test]
    fn set_title_rewrites_the_line_or_adds_one() {
        let new = Line::new("New").unwrap();
        let mut talk = Talk::parse(b"id: t1\r\nnote: x\r\n\r\n# Old\r\n\r\n## Talk\r\n");
        talk.set_title(&new);
        assert_eq!(
            utf8(&talk.to_bytes()),
            "id: t1\r\nnote: x\r\n\r\n# New\r\n\r\n## Talk\r\n"
        );
        let mut none = Talk::parse(b"id: t1\n\n## Talk\n");
        none.set_title(&new);
        assert_eq!(utf8(&none.to_bytes()), "id: t1\n\n# New\n\n## Talk\n");
        let mut bare = Talk::parse(b"id: t1");
        bare.set_title(&new);
        assert_eq!(utf8(&bare.to_bytes()), "id: t1\n# New\n");
    }

    /// Reading and writing a talk changes nothing but what the command
    /// changed: a hand edit and an unknown key survive an ask.
    #[test]
    fn a_talk_reads_back_as_written_and_keeps_hand_edits() {
        for bytes in [
            &b""[..],
            b"no header\n",
            b"id: t1\nstatus: asked\n\n# T\n\n## Talk\n\n### x owner\n\nhi",
            b"id: t1\r\n\r\n# T\r\n",
            b"\xff\xfe",
        ] {
            assert_eq!(Talk::parse(bytes).to_bytes(), bytes);
        }
        let text = "id: t3\nstatus: discussing\nmine: kept  \ncreated: x\n\n# T\n\nA note by hand.\n\n\
                    ## Talk\n\n### x owner\n\nhi\n";
        let mut file = open(Talk::parse(text.as_bytes()));
        file.talk.append(
            Speaker::Planner,
            stamp("2026-12-01T10:00:00Z"),
            &entry("Q?"),
        );
        file.transition(TalkTransition::Ask, stamp("2026-12-01T10:00:00Z"))
            .unwrap();
        assert_eq!(
            utf8(&file.talk.to_bytes()),
            text.replace("status: discussing", "status: asked")
                .replace("created: x\n", "created: x\nasked: 2026-12-01T10:00:00Z\n")
                + "\n### 2026-12-01T10:00:00Z planner\n\nQ?\n"
        );
    }
}
