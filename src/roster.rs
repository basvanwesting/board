//! The roster of agents: harness, model, effort and allowed roles. One file,
//! [`FILE`], at the root of the board-data clone: a plan's quota is per
//! account, not per project, so every project reads the same roster.
//!
//! One agent per line, seven words separated by blanks:
//!
//! ```text
//! <name> <harness> <model> <effort> <tier> <supplier> <roles>
//! ```
//!
//! Lines that are empty or start with `#` are skipped. The supplier is a
//! word of its own, not derived from the harness: an agy entry can run
//! another supplier's model.

use std::collections::{BTreeMap, hash_map::RandomState};
use std::ffi::OsStr;
use std::fmt;
use std::fs;
use std::hash::BuildHasher;
use std::io;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use crate::error::Error;
use crate::git::{Git, Oid};
use crate::harness::{Access, Ask, Failed, Harness, Session, Unavailable, find};
use crate::id::BriefId;
use crate::lint::{Finding, Problem};
use crate::project::{FileOf, copy_of};
use crate::review;
use crate::run::run_id;
use crate::session::Kept;

/// The roster's path, relative to the board-data root.
pub const FILE: &str = "agents.md";

/// How much a task asks of the model, lowest first.
///
/// A fixed set in code, not labels of the roster: three were approved
/// (owner, 2026-12-07, talk t17), and an order is what "this tier or
/// above" needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tier {
    Fast,
    Standard,
    Deep,
}

impl Tier {
    pub const ALL: [Tier; 3] = [Tier::Fast, Tier::Standard, Tier::Deep];

    pub fn word(self) -> &'static str {
        match self {
            Tier::Fast => "fast",
            Tier::Standard => "standard",
            Tier::Deep => "deep",
        }
    }
}

impl fmt::Display for Tier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.word())
    }
}

impl FromStr for Tier {
    type Err = String;

    fn from_str(word: &str) -> Result<Tier, String> {
        Tier::ALL
            .into_iter()
            .find(|tier| tier.word() == word)
            .ok_or_else(|| format!("`{word}` is no tier: {TIERS}"))
    }
}

const TIERS: &str = "fast, standard or deep";

const FORMAT: &str = "<name> <harness> <model> <effort> <tier> <supplier> <roles>";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    Work,
    Review,
    Agent,
}

impl Role {
    fn parse(word: &str) -> Option<Role> {
        match word {
            "work" => Some(Self::Work),
            "review" => Some(Self::Review),
            "agent" => Some(Self::Agent),
            _ => None,
        }
    }
}

/// One line of the roster.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Agent {
    pub name: String,
    pub harness: Harness,
    pub model: String,
    /// `None` for `-`: the harness's default.
    pub effort: Option<String>,
    pub tier: Tier,
    pub supplier: String,
    roles: Vec<Role>,
    /// The line as stored, which `board agents` prints.
    pub line: String,
}

impl Agent {
    /// Whether its harness's command is on `path`, the `PATH`'s value.
    pub fn installed(&self, path: Option<&OsStr>) -> bool {
        find(self.harness.command(), path).is_some()
    }

    pub(crate) fn launchable(
        &self,
        path: Option<&OsStr>,
        notes: &dyn Fn(String),
    ) -> Result<PathBuf, Unavailable> {
        self.harness.launchable(path).inspect_err(|why| {
            if matches!(why, Unavailable::State(_)) {
                notes(format!("note: {} passed over: {why}", self.name));
            }
        })
    }
}

/// The launch check of one selection (brief 133). Every entry of a
/// harness shares its state directory, so it is probed once per harness,
/// and a failed probe's `passed over` note names every entry of the
/// selection it covers, once. A harness whose launch failed with its
/// sign-in failure passes its other entries over the same way.
struct Launch<'a> {
    path: Option<&'a OsStr>,
    notes: &'a dyn Fn(String),
    /// The selection, in order, an entry possibly twice.
    entries: Vec<&'a Agent>,
    checked: Vec<(Harness, Result<PathBuf, Unavailable>)>,
    signed_out: Vec<Harness>,
}

impl<'a> Launch<'a> {
    fn new(path: Option<&'a OsStr>, notes: &'a dyn Fn(String), entries: Vec<&'a Agent>) -> Self {
        Self {
            path,
            notes,
            entries,
            checked: Vec::new(),
            signed_out: Vec::new(),
        }
    }

    /// The entry's program, or why it cannot start here.
    fn check(&mut self, agent: &Agent) -> Result<PathBuf, Unavailable> {
        if let Some((_, checked)) = self
            .checked
            .iter()
            .find(|(harness, _)| *harness == agent.harness)
        {
            return checked.clone();
        }
        let checked = agent.harness.launchable(self.path);
        if let Err(why @ Unavailable::State(_)) = &checked {
            let names = self.names(agent.harness, |_| true);
            (self.notes)(format!("note: {names} passed over: {why}"));
        }
        self.checked.push((agent.harness, checked.clone()));
        checked
    }

    /// After the launch of the entry `at` in the selection failed: whether
    /// that was its harness's sign-in failure, which passes the harness's
    /// later entries over.
    fn failed(&mut self, at: usize, failed: &Failed) {
        let agent = self.entries[at];
        if self.signed_out.contains(&agent.harness) || !agent.harness.signed_out(failed) {
            return;
        }
        self.signed_out.push(agent.harness);
        let launched: Vec<&str> = self.entries[..=at]
            .iter()
            .map(|entry| entry.name.as_str())
            .collect();
        let names = self.names(agent.harness, |other| {
            !launched.contains(&other.name.as_str())
        });
        if !names.is_empty() {
            (self.notes)(format!(
                "note: {names} passed over: {} failed to sign in for {}",
                agent.harness.command(),
                agent.name
            ));
        }
    }

    fn is_signed_out(&self, agent: &Agent) -> bool {
        self.signed_out.contains(&agent.harness)
    }

    /// The selection's entries of `harness` that `keep` keeps, each once.
    fn names(&self, harness: Harness, keep: impl Fn(&Agent) -> bool) -> String {
        let mut names: Vec<&str> = Vec::new();
        for agent in &self.entries {
            if agent.harness == harness && keep(agent) && !names.contains(&agent.name.as_str()) {
                names.push(&agent.name);
            }
        }
        names.join(", ")
    }
}

/// What is wrong with a line of the roster.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LineProblem {
    /// Word count of a malformed entry.
    Words(usize),
    /// A name outside `[a-z0-9-]`.
    Name(String),
    Harness(String),
    Tier(String),
    Role(String),
    RepeatedRole(String),
    /// A name an earlier line has, at that line.
    Duplicate {
        name: String,
        first: usize,
    },
}

impl fmt::Display for LineProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LineProblem::Words(n) => write!(f, "{n} words where an agent has seven: {FORMAT}"),
            LineProblem::Name(name) => {
                write!(f, "name `{}` is not of a-z, 0-9 and -", name.escape_debug())
            }
            LineProblem::Harness(word) => write!(
                f,
                "harness `{}` is not claude, codex or agy",
                word.escape_debug()
            ),
            LineProblem::Tier(word) => {
                write!(f, "tier `{}` is not {TIERS}", word.escape_debug())
            }
            LineProblem::Role(word) => {
                write!(
                    f,
                    "role `{}` is not work, review or agent",
                    word.escape_debug()
                )
            }
            LineProblem::RepeatedRole(word) => write!(f, "role `{word}` is repeated"),
            LineProblem::Duplicate { name, first } => {
                write!(f, "name `{name}` is line {first}'s too; names are unique")
            }
        }
    }
}

/// The roster as its file holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Roster {
    /// In file order, the lines that parse.
    agents: Vec<Agent>,
    /// By line number, from 1.
    problems: Vec<(usize, LineProblem)>,
}

impl Roster {
    /// Takes any text: what is wrong is in [`Roster::problems`], per line.
    pub fn parse(text: &str) -> Roster {
        let mut roster = Roster {
            agents: Vec::new(),
            problems: Vec::new(),
        };
        let mut names: Vec<(String, usize)> = Vec::new();
        for (at, line) in text.lines().enumerate() {
            let number = at + 1;
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            match agent(trimmed) {
                Err(problem) => roster.problems.push((number, problem)),
                Ok(agent) => match names.iter().find(|(name, _)| *name == agent.name) {
                    Some((name, first)) => roster.problems.push((
                        number,
                        LineProblem::Duplicate {
                            name: name.clone(),
                            first: *first,
                        },
                    )),
                    None => {
                        names.push((agent.name.clone(), number));
                        roster.agents.push(agent);
                    }
                },
            }
        }
        roster
    }

    /// The roster of the clone at `root`, for a command that needs it:
    /// refused while the file is missing or has a line that does not
    /// parse, as an entry dropped without a word would change who answers.
    pub fn load(root: &Path) -> Result<Roster, Error> {
        let file = root.join(FILE);
        let bytes = match fs::read(&file) {
            Ok(bytes) => Some(bytes),
            Err(source) if source.kind() == io::ErrorKind::NotFound => None,
            Err(source) => return Err(Error::io("read", &file, source)),
        };
        Self::checked(&file, bytes.as_deref())
    }

    pub(crate) fn load_commit(root: &Path, git: &Git, commit: &Oid) -> Result<Roster, Error> {
        let bytes = git
            .file(commit, FILE)
            .map_err(|why| Error::Git(format!("cannot read {FILE} at {commit}: {why}")))?;
        Self::checked(&root.join(FILE), bytes.as_deref())
    }

    fn checked(file: &Path, bytes: Option<&[u8]>) -> Result<Roster, Error> {
        let bytes = bytes.ok_or_else(|| {
            Error::Refused(format!(
                "no roster at {}: one agent per line, {FORMAT}",
                file.display()
            ))
        })?;
        let roster = Roster::parse(&String::from_utf8_lossy(bytes));
        if let Some((line, problem)) = roster.problems.first() {
            return Err(Error::Refused(format!(
                "{}:{line}: {problem}; fix the roster by hand",
                file.display()
            )));
        }
        Ok(roster)
    }

    pub fn agents(&self) -> &[Agent] {
        &self.agents
    }

    pub fn problems(&self) -> &[(usize, LineProblem)] {
        &self.problems
    }

    /// Include missing harnesses so one-offs can report each skipped entry.
    fn order(
        &self,
        command: OneOff,
        pick: &Pick,
        random: &mut impl FnMut() -> u64,
    ) -> Result<Vec<Try<'_>>, Error> {
        match pick {
            Pick::Name(name) => self
                .named(name)
                .map(|agent| {
                    vec![Try {
                        agent,
                        fallback: false,
                    }]
                })
                .ok_or_else(|| Error::Refused(format!("agent {name}: no such name in the roster"))),
            Pick::Tier { tier, not_supplier } => {
                let fit = self
                    .agents
                    .iter()
                    .filter(|agent| agent.roles.contains(&command.role()));
                let excluded =
                    |agent: &Agent| not_supplier.as_deref() == Some(agent.supplier.as_str());
                // Try another supplier at every fitting tier before falling back.
                let order: Vec<_> = [false, true]
                    .into_iter()
                    .flat_map(|fallback| {
                        by_tier(
                            fit.clone().filter(move |agent| excluded(agent) == fallback),
                            *tier,
                            random,
                        )
                        .into_iter()
                        .map(move |agent| Try { agent, fallback })
                    })
                    .collect();
                if order.is_empty() {
                    return Err(Error::Refused(format!(
                        "{command}: the roster has no eligible agent of tier {tier} or above"
                    )));
                }
                Ok(order)
            }
        }
    }

    /// A run starts one worker. On restart, `tried` names the agents of
    /// earlier runs, least recently tried first and the one that just ran
    /// last: agents not tried yet come first, the old supplier's after the
    /// others, since a failure can be supplier- or entry-specific; then the
    /// tried ones in that order, so the one that just failed is never the
    /// next pick while another fits (brief 129).
    pub(crate) fn worker(
        &self,
        tier: Tier,
        path: Option<&OsStr>,
        tried: &[String],
        notes: &dyn Fn(String),
        what: &str,
    ) -> Result<(&Agent, PathBuf), Error> {
        let previous = tried.last().and_then(|name| self.named(name));
        let fits = |agent: &&Agent| agent.tier >= tier && agent.roles.contains(&Role::Work);
        let fresh = self
            .agents
            .iter()
            .filter(fits)
            .filter(|agent| !tried.contains(&agent.name));
        let same_supplier =
            |agent: &Agent| previous.is_some_and(|old| old.supplier == agent.supplier);
        let mut random = random_words();
        let others = by_tier(
            fresh.clone().filter(|agent| !same_supplier(agent)),
            tier,
            &mut random,
        );
        let siblings = by_tier(
            fresh.filter(|agent| same_supplier(agent)),
            tier,
            &mut random,
        );
        let again = tried
            .iter()
            .filter_map(|name| self.named(name))
            .filter(fits);
        let mut blocked = false;
        let order: Vec<&Agent> = others.into_iter().chain(siblings).chain(again).collect();
        let mut launch = Launch::new(path, notes, order.clone());
        // Check in launch order, inside the claim transaction. An
        // unavailable worker never becomes the published assignment.
        for agent in order {
            match launch.check(agent) {
                Ok(program) => return Ok((agent, program)),
                Err(Unavailable::State(_)) => blocked = true,
                Err(Unavailable::Missing(_)) => {}
            }
        }
        if blocked {
            return Err(Error::harness_state(what));
        }
        Err(Error::Refused(format!(
            "{what}: it asks for a {tier} agent, and the roster has none installed with work at that tier or above"
        )))
    }

    /// The entry with this name.
    pub fn named(&self, name: &str) -> Option<&Agent> {
        self.agents.iter().find(|agent| agent.name == name)
    }

    pub(crate) fn has_supplier(&self, supplier: &str) -> bool {
        self.agents.iter().any(|agent| agent.supplier == supplier)
    }

    /// Asks `prompt` of the first entry of [`Roster::order`] that answers,
    /// in `cwd`. Each entry passed over or failed is a note, and so
    /// is the one that answered.
    pub fn ask(
        &self,
        command: OneOff,
        pick: &Pick,
        prompt: &str,
        cwd: &Path,
        path: Option<&OsStr>,
        notes: &dyn Fn(String),
    ) -> Result<String, Error> {
        self.ask_with(
            command,
            pick,
            Input::Plain(prompt),
            cwd,
            path,
            notes,
            Sessions::None,
        )
        .map(|asked| asked.text)
    }

    /// As [`Roster::ask`], for a review too: the reviewer `sessions` names
    /// is asked first, in its session, and the one that answers keeps a
    /// session for the next call.
    #[expect(clippy::too_many_arguments, reason = "one call site per command")]
    pub(crate) fn ask_with(
        &self,
        command: OneOff,
        pick: &Pick,
        mut input: Input<'_, '_>,
        cwd: &Path,
        path: Option<&OsStr>,
        notes: &dyn Fn(String),
        sessions: Sessions<'_>,
    ) -> Result<Asked, Error> {
        let mut failures = Vec::new();
        let mut blocked = false;
        let mut attempted = false;
        let mut prepared = false;
        let mut order = self.order(command, pick, &mut random_words())?;
        // The kept reviewer goes first, in its session, while today's
        // selection still holds it: its role and tier are the order's, and
        // so is whether its supplier is the fallback. If its turn fails,
        // the order follows as if nothing was kept, that entry included:
        // reuse is a preference, and a lost session is no lost reviewer.
        let mut kept = None;
        let mut digest = None;
        if let Sessions::Keep {
            kept: Some(before),
            another,
        } = sessions
        {
            match order
                .iter()
                .position(|entry| entry.agent.name == before.agent)
            {
                None => notes(format!(
                    "note: {} kept a review session but is no longer eligible, so selecting afresh",
                    before.agent
                )),
                // Another reviewer was asked for: the one that answered
                // before comes after the others of its kind (its own
                // supplier's fallback entries stay last), so a second
                // reviewer answers wherever the roster has one, and the
                // same one, without its session, where it has none. A
                // plain new draw would pick the same entry again whenever
                // it is alone at the lowest fitting tier.
                Some(at) if another => {
                    let entry = order.remove(at);
                    let end = order
                        .iter()
                        .rposition(|other| other.fallback == entry.fallback)
                        .map_or(at, |last| last + 1);
                    order.insert(end, entry);
                }
                Some(at) => {
                    kept = Some((order[at], Some(before.session.as_str())));
                    digest = before.digest.as_deref();
                }
            }
        }
        let tries: Vec<_> = kept
            .into_iter()
            .chain(order.iter().map(|entry| (*entry, None)))
            .collect();
        let mut launch = Launch::new(
            path,
            notes,
            tries.iter().map(|(entry, _)| entry.agent).collect(),
        );
        // The kept reviewer, once a check before its launch passed it
        // over: the same check would pass over its fresh try, so that try
        // is left out and the entry is noted and counted once.
        let mut passed_over = None;
        for (at, (Try { agent, fallback }, continued)) in tries.into_iter().enumerate() {
            if passed_over == Some(agent.name.as_str()) {
                continue;
            }
            if launch.is_signed_out(agent) {
                failures.push(format!("{}: signed out", agent.name));
                if continued.is_some() {
                    passed_over = Some(agent.name.as_str());
                }
                continue;
            }
            let program = match launch.check(agent) {
                Ok(program) => program,
                Err(why) => {
                    match why {
                        Unavailable::State(_) => blocked = true,
                        Unavailable::Missing(_) => {
                            notes(format!("note: {} passed over: {why}", agent.name));
                        }
                    }
                    failures.push(format!("{}: {why}", agent.name));
                    if continued.is_some() {
                        passed_over = Some(agent.name.as_str());
                    }
                    continue;
                }
            };
            // A follow-up in the session whose last turn had this content
            // gets the note alone (brief 133). Its diff is not spilled or
            // token-checked: a spill is for a reader that saw nothing,
            // which a fresh try after it still gets.
            let short = continued.is_some()
                && digest.is_some()
                && digest == input.resend().map(|resend| resend.digest.as_str());
            if !short
                && !prepared
                && let Input::Review { prompt, .. } = &mut input
            {
                prompt.prepare()?;
                prepared = true;
            }
            attempted = true;
            // Claude takes the id of a new session, and refuses one in use:
            // a new one per try, as two entries can share the harness.
            let picked = match (sessions, continued) {
                (Sessions::Keep { .. }, None) => Some(run_id()?),
                _ => None,
            };
            let session = match (continued, &picked) {
                (Some(id), _) => Session::Continue(id),
                (None, Some(picked)) => Session::Start { picked },
                (None, None) => Session::None,
            };
            // Otherwise the whole current input goes into a follow-up too:
            // the draft or the diff changed since the session's last turn.
            let text = match (continued, input.resend()) {
                (Some(_), Some(resend)) if short => match resend.note.as_str() {
                    "" => format!("{UNCHANGED} {NO_NOTE}"),
                    note => format!("{UNCHANGED} {NEW_NOTE}{note}"),
                },
                (Some(_), _) => format!("{CONTINUED}\n\n{}", input.text()),
                (None, _) => input.text().to_owned(),
            };
            match agent
                .harness
                .ask(
                    &program,
                    cwd,
                    &Ask {
                        model: &agent.model,
                        effort: agent.effort.as_deref(),
                        prompt: &text,
                        session,
                        access: match &input {
                            Input::Plain(_) | Input::Draft { .. } => Access::ReadOnly,
                            Input::Review {
                                board_root, state, ..
                            } => Access::BuildReview { board_root, state },
                        },
                    },
                )
                .and_then(|answer| {
                    if let Some(note) = answer.note {
                        notes(format!("note: {}: {note}", agent.name));
                    }
                    let text = input
                        .verify(&answer.text)
                        .map(str::to_owned)
                        .ok_or_else(|| Failed::Exit("did not read the diff file".to_owned()))?;
                    Ok((text, answer.session))
                }) {
                Ok((text, session)) => {
                    if continued.is_some() && !fallback {
                        notes(format!("note: {} continued its review session", agent.name));
                    }
                    notes(format!("answered by {}", agent.name));
                    if fallback {
                        let supplier = &agent.supplier;
                        let reason = match command {
                            OneOff::Agent => "the supplier named by --not-supplier",
                            OneOff::BriefReview(_) => "the draft read's last-placed supplier",
                            OneOff::Review(_) => "the builder's own supplier",
                        };
                        let outcome = if continued.is_some() {
                            "Continued this reviewer's session"
                        } else {
                            "No other supplier answered"
                        };
                        notes(format!("note: {supplier} is {reason}. {outcome}."));
                    }
                    return Ok(Asked {
                        text,
                        name: agent.name.clone(),
                        kept: session.map(|session| Kept {
                            agent: agent.name.clone(),
                            session,
                            digest: input.resend().map(|resend| resend.digest.clone()),
                        }),
                    });
                }
                Err(failed) => {
                    // A failed continue and a failed fresh try of the same
                    // entry are two failures, told apart in both places.
                    let (to_continue, continuing) = match continued {
                        Some(_) => (" to continue its review session", " (continuing)"),
                        None => ("", ""),
                    };
                    notes(format!(
                        "note: {} failed{to_continue}: {failed}",
                        agent.name
                    ));
                    failures.push(format!("{}{continuing}: {}", agent.name, brief(&failed)));
                    launch.failed(at, &failed);
                    // Its fresh try would fail to sign in the same way.
                    if continued.is_some() && launch.is_signed_out(agent) {
                        passed_over = Some(agent.name.as_str());
                    }
                }
            }
        }
        if blocked && !attempted {
            return Err(Error::harness_state(command));
        }
        Err(Error::Harness(format!(
            "{command}: no agent answered ({})",
            failures.join("; ")
        )))
    }
}

/// What opens a follow-up turn in a kept session.
const CONTINUED: &str = "This continues your earlier review in this session. The input below is \
the current one and replaces what you were given before: judge it as it stands now.";

/// What opens a follow-up whose input is unchanged since the session's
/// last turn but for the note: the note replaces an earlier one, so a
/// follow-up without one says so.
const UNCHANGED: &str = "This continues your earlier review in this session. The input you were \
given before is unchanged since your last turn but for its note, so it is not sent again: judge it \
as it stands now.";
const NEW_NOTE: &str = "The note below replaces any earlier one.";
const NO_NOTE: &str = "No note comes with this turn: an earlier one no longer applies.";

/// Whether a review keeps a reviewer session, and the one kept before.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Sessions<'a> {
    /// A one-off that leaves nothing behind.
    None,
    /// The reviewer that answers keeps a session. `kept` answered before:
    /// it is asked first, in its session, or with `another` after the
    /// other reviewers, without it.
    Keep {
        kept: Option<&'a Kept>,
        another: bool,
    },
}

/// An answer, and the session its reviewer kept for a follow-up.
pub(crate) struct Asked {
    pub(crate) text: String,
    pub(crate) name: String,
    pub(crate) kept: Option<Kept>,
}

pub(crate) enum Input<'a, 'checkout> {
    Plain(&'a str),
    /// A draft read's packet.
    Draft {
        text: &'a str,
        resend: &'a review::Resend,
    },
    Review {
        prompt: &'a mut review::Prompt<'checkout>,
        board_root: &'a Path,
        state: &'a Path,
    },
}

impl Input<'_, '_> {
    fn text(&self) -> &str {
        match self {
            Self::Plain(text) | Self::Draft { text, .. } => text,
            Self::Review { prompt, .. } => &prompt.text,
        }
    }

    /// What a follow-up of a kept session can send in its place.
    fn resend(&self) -> Option<&review::Resend> {
        match self {
            Self::Plain(_) => None,
            Self::Draft { resend, .. } => Some(resend),
            Self::Review { prompt, .. } => Some(&prompt.resend),
        }
    }

    /// The answer, once a spilled diff's token shows it was read. A short
    /// follow-up comes before any spill is written, so it checks none.
    fn verify<'a>(&self, answer: &'a str) -> Option<&'a str> {
        match self {
            Self::Plain(_) | Self::Draft { .. } => Some(answer.trim()),
            Self::Review { prompt, .. } => prompt.verify(answer),
        }
    }
}

/// Which command reports the result of a one-off.
#[derive(Clone, Copy)]
pub enum OneOff {
    Agent,
    /// The review of a worker run's build.
    Review(BriefId),
    /// The fresh read of a brief's draft.
    BriefReview(BriefId),
}

impl OneOff {
    fn role(self) -> Role {
        match self {
            // The fresh read is a reader's, as it was through `board agent`:
            // which entries may take it is the roster's, unchanged.
            Self::Agent | Self::BriefReview(_) => Role::Agent,
            Self::Review(_) => Role::Review,
        }
    }
}

impl fmt::Display for OneOff {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Agent => f.write_str("agent"),
            Self::Review(id) => write!(f, "review {id}"),
            Self::BriefReview(id) => write!(f, "review {id} --brief"),
        }
    }
}

/// A failure as the closing line names it: the notes before it have the
/// whole reason.
fn brief(failed: &Failed) -> String {
    match failed {
        Failed::Start(_) => "did not start".to_owned(),
        Failed::Exit(_) => "failed".to_owned(),
        Failed::Empty => "an empty answer".to_owned(),
        Failed::Denied(_) => "denied".to_owned(),
    }
}

/// Which entry `board agent` asks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pick {
    /// That entry, and no other: it answers or the command fails.
    Name(String),
    /// Eligible entries from this tier upward, with the excluded supplier last.
    Tier {
        tier: Tier,
        not_supplier: Option<String>,
    },
}

/// An entry to try, and whether it is of the supplier the caller asked against.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Try<'r> {
    agent: &'r Agent,
    fallback: bool,
}

fn by_tier<'a>(
    agents: impl Iterator<Item = &'a Agent>,
    minimum: Tier,
    random: &mut impl FnMut() -> u64,
) -> Vec<&'a Agent> {
    let mut tiers = BTreeMap::<Tier, BTreeMap<&str, Vec<&Agent>>>::new();
    for agent in agents.filter(|agent| agent.tier >= minimum) {
        tiers
            .entry(agent.tier)
            .or_default()
            .entry(&agent.supplier)
            .or_default()
            .push(agent);
    }
    let mut order = Vec::new();
    for tier in tiers.into_values() {
        // Drawing suppliers first gives each the same chance, however many
        // entries it has. Try a supplier's entries together at this tier.
        let mut suppliers: Vec<_> = tier.into_values().collect();
        shuffle(&mut suppliers, random);
        for mut entries in suppliers {
            shuffle(&mut entries, random);
            order.extend(entries);
        }
    }
    order
}

fn random_words() -> impl FnMut() -> u64 {
    // RandomState supplies process-seeded keys on Linux and macOS without
    // a dependency or a platform-specific randomness device.
    let seed = RandomState::new();
    let mut counter = 0u64;
    move || {
        counter += 1;
        seed.hash_one(counter)
    }
}

fn shuffle<T>(entries: &mut [T], random: &mut impl FnMut() -> u64) {
    for end in (1..entries.len()).rev() {
        let count = (end + 1) as u64;
        // Reject the incomplete bucket so every index is equally likely.
        let remainder = count.wrapping_neg() % count;
        let mut word = random();
        while word < remainder {
            word = random();
        }
        entries.swap(end, (word % count) as usize);
    }
}

fn agent(line: &str) -> Result<Agent, LineProblem> {
    let words: Vec<&str> = line.split_whitespace().collect();
    let [name, harness, model, effort, tier, supplier, roles] = words[..] else {
        return Err(LineProblem::Words(words.len()));
    };
    if !name
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return Err(LineProblem::Name(name.to_owned()));
    }
    let harness =
        Harness::parse(harness).ok_or_else(|| LineProblem::Harness(harness.to_owned()))?;
    let tier = tier
        .parse()
        .map_err(|_| LineProblem::Tier(tier.to_owned()))?;
    let mut allowed = Vec::new();
    for word in roles.split(',') {
        let role = Role::parse(word).ok_or_else(|| LineProblem::Role(word.to_owned()))?;
        if allowed.contains(&role) {
            return Err(LineProblem::RepeatedRole(word.to_owned()));
        }
        allowed.push(role);
    }
    Ok(Agent {
        name: name.to_owned(),
        harness,
        model: model.to_owned(),
        effort: (effort != "-").then(|| effort.to_owned()),
        tier,
        supplier: supplier.to_owned(),
        roles: allowed,
        line: line.to_owned(),
    })
}

/// The roster's findings, for every project's lint, as the file is every
/// project's: each line that does not parse, and each conflict copy of
/// the file (`agents.md.local`, …) beside it. A missing roster is no
/// finding: a board without one-offs needs none, and a command that needs
/// it says so.
///
/// Read from the files here, not through `Project`: the roster is no
/// project's, and a project's load reads only below its own directory.
pub(crate) fn findings(root: &Path) -> Result<Vec<Finding>, Error> {
    let mut findings = Vec::new();
    let file = root.join(FILE);
    match fs::read(&file) {
        Ok(bytes) => {
            findings.extend(
                Roster::parse(&String::from_utf8_lossy(&bytes))
                    .problems
                    .into_iter()
                    .map(|(line, problem)| Finding {
                        file: FILE.to_owned(),
                        line: Some(line),
                        problem: Problem::Roster(problem),
                    }),
            );
        }
        Err(source) if source.kind() == io::ErrorKind::NotFound => {}
        Err(source) => return Err(Error::io("read", &file, source)),
    }
    let entries = fs::read_dir(root).map_err(|source| Error::io("list", root, source))?;
    let mut copies = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|source| Error::io("list", root, source))?;
        if let Some(name) = entry.file_name().to_str()
            && copy_of(name) == Some(FileOf::Roster)
        {
            copies.push(name.to_owned());
        }
    }
    copies.sort();
    findings.extend(copies.into_iter().map(|file| Finding {
        file,
        line: None,
        problem: Problem::LocalCopy(FileOf::Roster),
    }));
    Ok(findings)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROSTER: &str = "\
# name harness model effort tier supplier roles

claude-fast claude haiku - fast anthropic work,review,agent
codex-std codex gpt-m low standard openai work,review,agent
claude-deep claude opus high deep anthropic work,review,agent
agy-std agy gemini-x  medium standard google review,agent
codex-deep codex gpt-l high deep openai work,review
";

    fn names<'r>(order: &[Try<'r>]) -> Vec<(&'r str, bool)> {
        order
            .iter()
            .map(|t| (t.agent.name.as_str(), t.fallback))
            .collect()
    }

    fn tier(tier: Tier, not: Option<&str>) -> Pick {
        Pick::Tier {
            tier,
            not_supplier: not.map(str::to_owned),
        }
    }

    #[test]
    fn a_line_is_seven_words_and_comments_and_blank_lines_are_skipped() {
        let roster = Roster::parse(ROSTER);
        assert_eq!(roster.problems(), []);
        let agy = &roster.agents()[3];
        assert_eq!(
            (
                agy.name.as_str(),
                agy.harness,
                agy.model.as_str(),
                agy.effort.as_deref(),
                agy.tier,
                agy.supplier.as_str(),
                agy.line.as_str()
            ),
            (
                "agy-std",
                Harness::Agy,
                "gemini-x",
                Some("medium"),
                Tier::Standard,
                "google",
                "agy-std agy gemini-x  medium standard google review,agent"
            )
        );
        assert_eq!(roster.agents()[0].effort, None);
        assert_eq!(agy.roles, [Role::Review, Role::Agent]);
    }

    #[test]
    fn each_line_that_does_not_parse_is_a_problem_of_its_own() {
        let roster = Roster::parse(
            "a claude m - fast x work\n\
             b claude m - fast\n\
             c claude m - fast x work y\n\
             D claude m - fast x work\n\
             e gemini m - fast x work\n\
             f claude m - huge x work\n\
             a codex m - deep y review\n",
        );
        assert_eq!(
            roster.problems(),
            [
                (2, LineProblem::Words(5)),
                (3, LineProblem::Words(8)),
                (4, LineProblem::Name("D".to_owned())),
                (5, LineProblem::Harness("gemini".to_owned())),
                (6, LineProblem::Tier("huge".to_owned())),
                (
                    7,
                    LineProblem::Duplicate {
                        name: "a".to_owned(),
                        first: 1
                    }
                ),
            ]
        );
        assert_eq!(roster.agents().len(), 1);
    }

    #[test]
    fn supplier_odds_are_even_and_each_tier_is_exhausted_before_the_next() {
        let roster = Roster::parse(
            "x1 claude m - standard x agent\n\
             x2 claude m - standard x agent\n\
             y1 codex m - standard y agent\n\
             excluded-low claude m - standard z agent\n\
             excluded-high claude m - deep z agent\n\
             higher agy m - deep a agent\n\
             worker claude m - standard q work",
        );
        assert_eq!(roster.problems(), []);
        let mut first = BTreeMap::<&str, usize>::new();
        let hash = std::hash::BuildHasherDefault::<std::hash::DefaultHasher>::new();
        for seed in 0..4096u64 {
            let mut index = 0u64;
            let mut random = || {
                index += 1;
                hash.hash_one((seed, index))
            };
            let order = roster
                .order(OneOff::Agent, &tier(Tier::Standard, Some("z")), &mut random)
                .unwrap();
            *first.entry(order[0].agent.name.as_str()).or_default() += 1;
            assert!(
                order[..3]
                    .iter()
                    .all(|entry| entry.agent.tier == Tier::Standard)
            );
            let first_three = names(&order[..3]);
            assert!(matches!(
                first_three.as_slice(),
                [("y1", false), ("x1", false), ("x2", false)]
                    | [("y1", false), ("x2", false), ("x1", false)]
                    | [("x1", false), ("x2", false), ("y1", false)]
                    | [("x2", false), ("x1", false), ("y1", false)]
            ));
            assert_eq!(
                names(&order[3..]),
                [
                    ("higher", false),
                    ("excluded-low", true),
                    ("excluded-high", true)
                ]
            );
        }
        assert!((1800..=2296).contains(&first["y1"]), "{first:?}");
        assert!(first["x1"] > 0 && first["x2"] > 0, "{first:?}");
    }

    #[test]
    fn the_supplier_asked_against_comes_last_in_the_same_order() {
        let roster = Roster::parse(ROSTER);
        assert_eq!(
            names(
                &roster
                    .order(
                        OneOff::Review(BriefId::new(1)),
                        &tier(Tier::Standard, Some("openai")),
                        &mut || 42
                    )
                    .unwrap()
            ),
            [
                ("agy-std", false),
                ("claude-deep", false),
                ("codex-std", true),
                ("codex-deep", true)
            ]
        );
    }

    #[test]
    fn a_name_is_that_entry_alone() {
        let roster = Roster::parse(ROSTER);
        assert_eq!(
            names(
                &roster
                    .order(
                        OneOff::Agent,
                        &Pick::Name("codex-deep".to_owned()),
                        &mut || 42
                    )
                    .unwrap()
            ),
            [("codex-deep", false)]
        );
        assert!(
            roster
                .order(OneOff::Agent, &Pick::Name("nobody".to_owned()), &mut || 42)
                .is_err()
        );
        let fast_only = Roster::parse("a claude m - fast x agent\n");
        assert!(
            fast_only
                .order(OneOff::Agent, &tier(Tier::Deep, None), &mut || 42)
                .is_err()
        );
    }
}
