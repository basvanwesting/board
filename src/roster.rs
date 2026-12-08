//! The roster of agents: which harness, model and effort answers a one-off
//! (`board agent`), in the owner's order of preference. One file,
//! [`FILE`], at the root of the board-data clone: a plan's quota is per
//! account, not per project, so every project reads the same roster.
//!
//! One agent per line, six words separated by blanks:
//!
//! ```text
//! <name> <harness> <model> <effort> <tier> <supplier>
//! ```
//!
//! Lines that are empty or start with `#` are skipped. The supplier is a
//! word of its own, not derived from the harness: an agy entry can run
//! another supplier's model. The order of the lines is the owner's order
//! within a tier.

use std::ffi::OsStr;
use std::fmt;
use std::fs;
use std::io;
use std::path::Path;
use std::str::FromStr;

use crate::error::Error;
use crate::harness::{Failed, Harness, find};
use crate::id::BriefId;
use crate::lint::{Finding, Problem};
use crate::project::{FileOf, copy_of};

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
    /// The line as stored, which `board agents` prints.
    pub line: String,
}

impl Agent {
    /// Whether its harness's command is on `path`, the `PATH`'s value.
    pub fn installed(&self, path: Option<&OsStr>) -> bool {
        find(self.harness.command(), path).is_some()
    }
}

/// What is wrong with a line of the roster.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LineProblem {
    /// Not six words: how many it has.
    Words(usize),
    /// A name outside `[a-z0-9-]`.
    Name(String),
    Harness(String),
    Tier(String),
    /// A name an earlier line has, at that line.
    Duplicate {
        name: String,
        first: usize,
    },
}

impl fmt::Display for LineProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LineProblem::Words(n) => write!(
                f,
                "{n} words where an agent has six: \
                 <name> <harness> <model> <effort> <tier> <supplier>"
            ),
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
        let text = match fs::read(&file) {
            Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
            Err(source) if source.kind() == io::ErrorKind::NotFound => {
                return Err(Error::Refused(format!(
                    "no roster at {}: one agent per line, \
                     <name> <harness> <model> <effort> <tier> <supplier>",
                    file.display()
                )));
            }
            Err(source) => return Err(Error::io("read", &file, source)),
        };
        let roster = Roster::parse(&text);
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

    /// The entries to try for `pick`, in order, installed or not: one
    /// whose harness is not on the `PATH` is passed over when it is its
    /// turn, and named then.
    pub fn order(&self, pick: &Pick) -> Result<Vec<Try<'_>>, Error> {
        match pick {
            Pick::Name(name) => self
                .agents
                .iter()
                .find(|agent| agent.name == *name)
                .map(|agent| {
                    vec![Try {
                        agent,
                        fallback: false,
                    }]
                })
                .ok_or_else(|| Error::Refused(format!("agent {name}: no such name in the roster"))),
            Pick::Tier { tier, not_supplier } => {
                // The lowest tier that does first: a deep model on a task
                // a standard one can do is the waste the roster is for.
                // Stable, so file order holds within a tier.
                let mut fit: Vec<&Agent> = self
                    .agents
                    .iter()
                    .filter(|agent| agent.tier >= *tier)
                    .collect();
                fit.sort_by_key(|agent| agent.tier);
                let excluded =
                    |agent: &Agent| not_supplier.as_deref() == Some(agent.supplier.as_str());
                let mut order: Vec<Try> = fit
                    .iter()
                    .filter(|agent| !excluded(agent))
                    .map(|agent| Try {
                        agent,
                        fallback: false,
                    })
                    .collect();
                // The supplier asked against answers when no other can:
                // a review by the same supplier beats none (owner,
                // 2026-12-07: "do a same harness fallback, but still
                // report the failure"), and the notes report it.
                order.extend(fit.iter().filter(|agent| excluded(agent)).map(|agent| Try {
                    agent,
                    fallback: true,
                }));
                if order.is_empty() {
                    return Err(Error::Refused(format!(
                        "agent --tier {tier}: the roster has no agent of that tier or above"
                    )));
                }
                Ok(order)
            }
        }
    }

    /// The first installed agent in tier order, with file order within a
    /// tier. On restart, the old supplier's agents come after the others,
    /// with the old agent last. A brief always asks for at least `tier`
    /// (planner, talk t17). A run starts one agent, and an agent
    /// that fails mid-run has the brief in some state only the board tells.
    pub fn worker(
        &self,
        tier: Tier,
        path: Option<&OsStr>,
        previous: Option<&str>,
    ) -> Option<&Agent> {
        let previous_agent = previous.and_then(|name| self.named(name));
        // A quota or login failure can affect the whole supplier. If there
        // is no other supplier, try the old supplier's other agents first.
        let order = self
            .order(&Pick::Tier {
                tier,
                not_supplier: previous_agent.map(|agent| agent.supplier.clone()),
            })
            .ok()?;
        order
            .into_iter()
            .map(|entry| entry.agent)
            .filter(|agent| Some(agent.name.as_str()) != previous)
            .chain(previous_agent.filter(|agent| agent.tier >= tier))
            .find(|agent| agent.installed(path))
    }

    /// The entry with this name.
    pub fn named(&self, name: &str) -> Option<&Agent> {
        self.agents.iter().find(|agent| agent.name == name)
    }

    /// Asks `prompt` of the first entry of [`Roster::order`] that answers,
    /// in `cwd`. `find` says where a harness's command is, `None` when it is
    /// not installed. Each entry passed over or failed is a note, and so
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
        let mut failures = Vec::new();
        for Try { agent, fallback } in self.order(pick)? {
            let Some(program) = find(agent.harness.command(), path) else {
                let why = format!("{} is not installed", agent.harness.command());
                notes(format!("note: {} passed over: {why}", agent.name));
                failures.push(format!("{}: {why}", agent.name));
                continue;
            };
            match agent.harness.ask(
                command,
                &program,
                cwd,
                &agent.model,
                agent.effort.as_deref(),
                prompt,
            ) {
                Ok(answer) => {
                    if let Some(note) = answer.note {
                        notes(format!("note: {}: {note}", agent.name));
                    }
                    notes(match (fallback, command) {
                        (true, OneOff::Agent) => format!(
                            "answered by {}, of {}: the supplier --not-supplier names, \
                             as no other answered",
                            agent.name, agent.supplier
                        ),
                        (true, OneOff::Review(_)) => format!(
                            "answered by {}, of {}: review by the builder's own supplier, \
                             a fallback to report as no other answered",
                            agent.name, agent.supplier
                        ),
                        (false, _) => format!("answered by {}", agent.name),
                    });
                    return Ok(answer.text);
                }
                Err(failed) => {
                    notes(format!("note: {} failed: {failed}", agent.name));
                    failures.push(format!("{}: {}", agent.name, brief(&failed)));
                }
            }
        }
        Err(Error::Harness(format!(
            "{command}: no agent answered ({})",
            failures.join("; ")
        )))
    }
}

/// Which command reports the result of a one-off.
#[derive(Clone, Copy)]
pub enum OneOff {
    Agent,
    Review(BriefId),
}

impl fmt::Display for OneOff {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Agent => f.write_str("agent"),
            Self::Review(id) => write!(f, "review {id}"),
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
    /// The first installed entry of this tier or above, the lowest such
    /// tier first, not of `not_supplier`; when it fails, the next, and
    /// those of `not_supplier` last.
    Tier {
        tier: Tier,
        not_supplier: Option<String>,
    },
}

/// An entry to try, and whether it is of the supplier the caller asked
/// against.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Try<'r> {
    pub agent: &'r Agent,
    pub fallback: bool,
}

fn agent(line: &str) -> Result<Agent, LineProblem> {
    let words: Vec<&str> = line.split_whitespace().collect();
    let [name, harness, model, effort, tier, supplier] = words[..] else {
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
    Ok(Agent {
        name: name.to_owned(),
        harness,
        model: model.to_owned(),
        effort: (effort != "-").then(|| effort.to_owned()),
        tier,
        supplier: supplier.to_owned(),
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
# name harness model effort tier supplier

claude-fast claude haiku - fast anthropic
codex-std codex gpt-m low standard openai
claude-deep claude opus high deep anthropic
agy-std agy gemini-x  medium standard google
codex-deep codex gpt-l high deep openai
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
    fn a_line_is_six_words_and_comments_and_blank_lines_are_skipped() {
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
                "agy-std agy gemini-x  medium standard google"
            )
        );
        assert_eq!(roster.agents()[0].effort, None);
    }

    #[test]
    fn each_line_that_does_not_parse_is_a_problem_of_its_own() {
        let roster = Roster::parse(
            "a claude m - fast x\n\
             b claude m - fast\n\
             c claude m - fast x y\n\
             D claude m - fast x\n\
             e gemini m - fast x\n\
             f claude m - huge x\n\
             a codex m - deep y\n",
        );
        assert_eq!(
            roster.problems(),
            [
                (2, LineProblem::Words(5)),
                (3, LineProblem::Words(7)),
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
    fn a_tier_takes_the_lowest_tier_that_fits_first_in_file_order() {
        let roster = Roster::parse(ROSTER);
        assert_eq!(
            names(&roster.order(&tier(Tier::Standard, None)).unwrap()),
            [
                ("codex-std", false),
                ("agy-std", false),
                ("claude-deep", false),
                ("codex-deep", false)
            ]
        );
        assert_eq!(
            names(&roster.order(&tier(Tier::Deep, None)).unwrap()),
            [("claude-deep", false), ("codex-deep", false)]
        );
    }

    #[test]
    fn the_supplier_asked_against_comes_last_in_the_same_order() {
        let roster = Roster::parse(ROSTER);
        assert_eq!(
            names(&roster.order(&tier(Tier::Standard, Some("openai"))).unwrap()),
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
            names(&roster.order(&Pick::Name("codex-deep".to_owned())).unwrap()),
            [("codex-deep", false)]
        );
        assert!(roster.order(&Pick::Name("nobody".to_owned())).is_err());
        let fast_only = Roster::parse("a claude m - fast x\n");
        assert!(fast_only.order(&tier(Tier::Deep, None)).is_err());
    }
}
