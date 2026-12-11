//! What `board` knows of each agent harness it starts: the command's name,
//! the arguments of a call, how the prompt goes in and how the answer is
//! read out. Keep invocation details in one place per harness. The
//! instructions `board run` gives a worker are composed in `run.rs`.
//!
//! The facts are from trials of each harness's own command line: codex in
//! brief 63, agy in brief 64, claude in brief 65 (their reports, on the
//! board). With `src/git.rs` and `src/tui/outside.rs` the only place that
//! spawns a process (`clippy.toml`); it never spawns git.
//!
//! Every call is an argument vector, never a shell line: a prompt or a
//! model name is one argument whatever it holds.

use std::env;
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use serde_json::{Value, json};

/// A harness `board` starts, by the name of its command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Harness {
    Claude,
    Codex,
    Agy,
}

impl Harness {
    pub const ALL: [Harness; 3] = [Harness::Claude, Harness::Codex, Harness::Agy];

    /// The command on the `PATH`, which is also the roster's word for it.
    pub fn command(self) -> &'static str {
        match self {
            Harness::Claude => "claude",
            Harness::Codex => "codex",
            Harness::Agy => "agy",
        }
    }

    pub fn parse(word: &str) -> Option<Harness> {
        Harness::ALL
            .into_iter()
            .find(|harness| harness.command() == word)
    }

    pub(crate) fn launchable(self, path: Option<&OsStr>) -> Result<PathBuf, Unavailable> {
        let program = find(self.command(), path).ok_or(Unavailable::Missing(self.command()))?;
        let dir = self.state_dir();
        if !writable(&dir) {
            return Err(Unavailable::State(dir));
        }
        Ok(program)
    }

    fn state_dir(self) -> PathBuf {
        self.state_dir_with(|name| env::var_os(name), env::home_dir().as_deref())
    }

    fn state_dir_with(
        self,
        var: impl Fn(&str) -> Option<OsString>,
        home: Option<&Path>,
    ) -> PathBuf {
        // Codex 0.174.0 documents CODEX_HOME, Claude Code 2.1.337
        // documents CLAUDE_CONFIG_DIR. Agy 1.5.25 uses HOME for its
        // documented app-data directory, including the agentapi helper
        // (brief 102); there is no documented directory override.
        let (override_var, default) = match self {
            Self::Codex => (Some("CODEX_HOME"), ".codex"),
            Self::Claude => (Some("CLAUDE_CONFIG_DIR"), ".claude"),
            Self::Agy => (None, ".gemini/antigravity-cli"),
        };
        override_var
            .and_then(var)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.unwrap_or_else(|| Path::new("")).join(default))
    }

    /// The one-off: `prompt` answered on `model`, at `effort`
    /// (`None`: the harness's default, no flag), with its harness-specific
    /// restrictions. Codex uses a read-only sandbox; agy gets a read-only
    /// instruction in the prompt as a net against parallel writes.
    ///
    /// A kept or continued session takes the same restrictions as a
    /// one-off without one: every harness reads them from the call, not
    /// from the session, so a follow-up is as read-only as the first turn.
    /// Trials of brief 115 (Claude Code 2.1.340, Codex 0.175.0, Agy
    /// 1.5.27): each recalled the first turn in the second; claude denied
    /// a shell write in the resumed turn and codex's failed on its
    /// read-only mount; an unknown id failed all three (exit 1).
    fn one_off(
        self,
        model: &str,
        effort: Option<&str>,
        prompt: &str,
        diff_file: Option<&Path>,
        session: Session<'_>,
    ) -> Call {
        let mut args: Vec<String> = Vec::new();
        let mut arg = |word: &str| args.push(word.to_owned());
        match self {
            // Shown by brief 65's trial: an edit tool and a shell write
            // both refused, the file unchanged.
            // - `--tools`: the edit tools are not there at all, so no
            //   permission rule can let one through.
            // - `--restricted`: the user's, project's and local settings are
            //   not read, so an allow rule of theirs (this checkout allows
            //   `codex exec`) cannot let a write through either.
            // - `--strict-mcp-config`: no MCP server, as the account's
            //   connectors (a drive, a document store) are writes outside
            //   the directory.
            // - `dontAsk`: a call no rule allows is denied, not asked.
            // - the deny of `--output`: an allow rule matches a prefix, and
            //   `git diff`, `git log` and `git show` write any file with
            //   `--output=<file>` (shown by the trial, then refused with
            //   the deny; git takes no abbreviation of it).
            Harness::Claude => {
                for word in ["-p", "--model", model] {
                    arg(word);
                }
                if let Some(effort) = effort {
                    arg("--effort");
                    arg(effort);
                }
                for word in [
                    "--restricted",
                    "--tools",
                    "Read,Grep,Glob,Bash",
                    "--strict-mcp-config",
                    "--permission-mode",
                    "dontAsk",
                    "--allowedTools",
                ] {
                    arg(word);
                }
                for command in GIT_READS {
                    arg(&format!("Bash({command}:*)"));
                }
                for word in ["--disallowedTools", "Bash(*--output*)"] {
                    arg(word);
                }
                if let Some(path) = diff_file {
                    // Brief 120, Claude 2.1.340: Read needed this grant in
                    // both checkouts. The adjacent record and an unrelated
                    // file were still denied. --add-dir skips CLAUDE.md by
                    // default, --restricted ignores local settings, and the
                    // added directory contains only the patch.
                    arg("--add-dir");
                    arg(&path.parent().expect("patch directory").to_string_lossy());
                }
                match session {
                    Session::None => arg("--no-session-persistence"),
                    Session::Start { picked } => {
                        arg("--session-id");
                        arg(picked);
                    }
                    Session::Continue(id) => {
                        arg("--resume");
                        arg(id);
                    }
                }
                for word in ["--output-format", "text"] {
                    arg(word);
                }
            }
            // Brief 63, item 5: the sandbox refuses a write; `--ephemeral`
            // keeps no session file; `-` reads the prompt from stdin; the
            // last message alone on stdout.
            //
            // A kept session leaves `--ephemeral` out and asks for
            // `--json`: only the events name the thread to resume, so the
            // answer is read from them (`codex_answer`). `resume` takes no
            // `-s`: the sandbox is an exec option, before it, and held in
            // the resumed turn of brief 115's trial.
            Harness::Codex => {
                arg("exec");
                let model_and_effort = |arg: &mut dyn FnMut(&str)| {
                    arg("-m");
                    arg(model);
                    if let Some(effort) = effort {
                        arg("-c");
                        arg(&format!("model_reasoning_effort={effort}"));
                    }
                };
                match session {
                    Session::None => {
                        model_and_effort(&mut arg);
                        for word in ["-s", "read-only", "--ephemeral", "--skip-git-repo-check"] {
                            arg(word);
                        }
                    }
                    Session::Start { .. } => {
                        model_and_effort(&mut arg);
                        for word in ["-s", "read-only", "--skip-git-repo-check", "--json"] {
                            arg(word);
                        }
                    }
                    Session::Continue(id) => {
                        for word in ["-s", "read-only", "--skip-git-repo-check", "resume"] {
                            arg(word);
                        }
                        model_and_effort(&mut arg);
                        arg("--json");
                        arg(id);
                    }
                }
                arg("-");
            }
            // Let agy select the headless mode after login. In 1.5.25,
            // explicit --mode auto checks eligibility too early. The
            // read-only prompt reduces unintended parallel writes.
            // Brief 102: Agy 1.5.25 denied the headless HEAD read until
            // given this file rule. File and shell writes to .git still
            // failed. A large review permits the exact spill path as well:
            // the headless Read trial denied an unlisted path, and the
            // exact rule read the state-directory patch in both a clone
            // and a linked worktree on 1.5.27 (brief 120).
            // Keep the caller's prompt intact. The stream-json input
            // line needs stream-json output.
            Harness::Agy => {
                for word in [
                    "--input-format",
                    "stream-json",
                    "--output-format",
                    "stream-json",
                    "--model",
                    model,
                ] {
                    arg(word);
                }
                if let Some(effort) = effort {
                    arg("--effort");
                    arg(effort);
                }
                // Agy keeps every conversation; the result line names it.
                if let Session::Continue(id) = session {
                    arg("--conversation");
                    arg(id);
                }
                arg("--settings");
                let mut allow = vec!["read_file(.git/HEAD)".to_owned()];
                if let Some(path) = diff_file {
                    allow.push(format!("read_file({})", path.display()));
                }
                arg(&json!({"permissions": {"allow": allow}}).to_string());
            }
        }
        let stdin = match self {
            Harness::Claude | Harness::Codex => prompt.as_bytes().to_vec(),
            Harness::Agy => {
                let line = json!({
                    "event": "user",
                    "message": {"role": "user", "content": format!("{AGY_READ_ONLY_LINE}\n\n{prompt}")},
                });
                format!("{line}\n").into_bytes()
            }
        };
        Call { args, stdin }
    }

    /// The answer of a finished one-off, or why there is none.
    ///
    /// An empty answer is a failure, including when agy reports a denial
    /// without having produced anything useful.
    fn answer(self, output: &Output, session: Session<'_>) -> Result<Answer, Failed> {
        let plain = |session: Option<&str>| {
            if !output.status.success() {
                return Err(Failed::Exit(exited(output)));
            }
            Ok(Answer {
                text: String::from_utf8_lossy(&output.stdout).into_owned(),
                note: None,
                session: session.map(str::to_owned),
            })
        };
        let mut answer = match (self, session) {
            (Harness::Claude, Session::None) | (Harness::Codex, Session::None) => plain(None)?,
            (Harness::Claude, Session::Start { picked: id } | Session::Continue(id)) => {
                plain(Some(id))?
            }
            (Harness::Codex, Session::Start { .. } | Session::Continue(_)) => codex_answer(output)?,
            (Harness::Agy, _) => agy_answer(output)?,
        };
        if session == Session::None {
            answer.session = None;
        }
        if answer.text.trim().is_empty() {
            return Err(Failed::Empty);
        }
        Ok(answer)
    }

    /// Runs the one-off with `program` in `cwd`.
    pub(crate) fn ask(self, program: &Path, cwd: &Path, ask: &Ask<'_>) -> Result<Answer, Failed> {
        let session = ask.session;
        let call = self.one_off(ask.model, ask.effort, ask.prompt, ask.diff_file, session);
        #[expect(
            clippy::disallowed_methods,
            reason = "a harness, never git: see the module"
        )]
        let mut command = Command::new(program);
        let mut child = command
            .args(&call.args)
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            // Usually kept, not shown: harness noise is neither the answer
            // nor `board`'s message. An agy denial includes its stderr in
            // the note, even when a partial answer is returned.
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|source| Failed::Start(source.to_string()))?;
        let mut stdin = child.stdin.take().expect("stdin was piped");
        // On a thread: a harness may print more than a pipe holds before it
        // has read the whole prompt. A harness that exits before reading it
        // closes the pipe; its exit status says what went wrong.
        let output = thread::scope(|scope| {
            scope.spawn(move || {
                let _ = stdin.write_all(&call.stdin);
            });
            child.wait_with_output()
        })
        .map_err(|source| Failed::Start(source.to_string()))?;
        self.answer(&output, session)
    }
}

/// What a one-off is asked, and on what.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Ask<'a> {
    pub(crate) model: &'a str,
    /// `None`: the harness's default.
    pub(crate) effort: Option<&'a str>,
    pub(crate) prompt: &'a str,
    /// A spilled review's patch, which the harness has to be let read.
    pub(crate) diff_file: Option<&'a Path>,
    pub(crate) session: Session<'a>,
}

/// Whether a one-off keeps a harness session for a follow-up turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Session<'a> {
    /// Nothing kept: `board agent`.
    None,
    /// Kept for a follow-up. `picked` is the id for the harness that takes
    /// one at the start (claude); codex and agy make their own, read from
    /// their output.
    Start { picked: &'a str },
    /// One more turn in a kept session.
    Continue(&'a str),
}

#[derive(Debug)]
pub(crate) enum Unavailable {
    Missing(&'static str),
    State(PathBuf),
}

impl fmt::Display for Unavailable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Missing(command) => write!(f, "{command} is not installed"),
            Self::State(dir) => write!(f, "{} is not writable here", dir.display()),
        }
    }
}

fn writable(dir: &Path) -> bool {
    let Ok(absolute) = std::path::absolute(dir) else {
        return false;
    };
    // Let a first launch create its own state directories. Mode bits
    // alone miss sandbox mounts; attempt the same kind of write instead.
    for parent in absolute.ancestors() {
        match fs::symlink_metadata(parent) {
            Ok(_) => return probe_write(parent),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(_) => return false,
        }
    }
    false
}

fn probe_write(dir: &Path) -> bool {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    loop {
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let probe = dir.join(format!(".board-write-{}-{number}", std::process::id()));
        match File::options().write(true).create_new(true).open(&probe) {
            Ok(_) => return fs::remove_file(probe).is_ok(),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(_) => return false,
        }
    }
}

/// A prompt-level net against writes colliding with a worker in this checkout.
const AGY_READ_ONLY_LINE: &str = "This is a read-only one-off: change no files and make no commits, since a worker may be building in this checkout.";

/// A worker run: started on a prompt, or an ended run continued with one
/// more line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Work<'a> {
    /// `run` is the run id `board` picks, for the harness that takes one
    /// ([`Harness::picks_run_id`]); `None` for the others.
    Start {
        prompt: &'a str,
        run: Option<&'a str>,
    },
    Continue {
        run: &'a str,
        line: &'a str,
    },
}

/// Inputs [`Harness::work_with`] reads to build harness worker arguments.
struct WorkEnv<'a> {
    board_root: &'a Path,
    state: &'a Path,
    /// Base for relative paths; `None` uses the process's current directory.
    cwd: Option<&'a Path>,
    home: Option<&'a Path>,
    var: &'a dyn Fn(&str) -> Option<OsString>,
}

/// The `-c` override for Codex's `sandbox_workspace_write.writable_roots`:
/// the board-data clone, its `.git`, every harness's state directory (in
/// [`Harness::ALL`] order), and `<state>/board` for review session records.
///
/// Each root is canonicalized and checked to be an existing UTF-8 directory
/// (TOML strings are UTF-8, so non-UTF-8 paths are omitted). Passing
/// `-c sandbox_workspace_write.writable_roots=[…]` replaces any
/// `writable_roots` set in `~/.codex/config.toml` for the invocation.
/// On Codex 0.175.0 (brief 119), bubblewrap fails on an absent root under
/// a writable parent such as `/tmp` (`No such file or directory`), panics
/// on a non-directory, and aborts if a writable root crosses a symlink
/// inside a writable parent, while an absent root under a read-only parent
/// still refuses `mkdir`. Omitting absent or non-UTF-8 roots leaves them
/// to automatic approval rather than widening to a parent such as `$HOME`.
fn codex_writable_roots(env: &WorkEnv<'_>) -> String {
    let mut candidates = Vec::with_capacity(2 + Harness::ALL.len() + 1);
    candidates.push(env.board_root.to_path_buf());
    candidates.push(env.board_root.join(".git"));
    for harness in Harness::ALL {
        candidates.push(harness.state_dir_with(env.var, env.home));
    }
    candidates.push(env.state.join("board"));

    let mut formatted = String::from("sandbox_workspace_write.writable_roots=[");
    let mut first = true;
    for candidate in candidates {
        let path = match env.cwd {
            Some(base) if candidate.is_relative() => base.join(candidate),
            _ => candidate,
        };
        let Ok(canonical) = fs::canonicalize(&path) else {
            continue;
        };
        if !canonical.is_dir() {
            continue;
        }
        let Some(text) = canonical.to_str() else {
            continue;
        };
        if !first {
            formatted.push(',');
        }
        first = false;
        formatted.push_str(&toml_string(text));
    }
    formatted.push(']');
    formatted
}

/// Formats `value` as a TOML basic string (`"…"`).
fn toml_string(value: &str) -> String {
    use std::fmt::Write as _;

    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\u{08}' => out.push_str("\\b"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\u{0c}' => out.push_str("\\f"),
            '\r' => out.push_str("\\r"),
            '\x00'..='\x1f' | '\x7f' => {
                let _ = write!(out, "\\u{:04x}", ch as u32);
            }
            _ => out.push(ch),
        }
    }
    out.push('"');
    out
}

/// A leading hyphen is content, but harness CLIs can parse it as an option.
/// A newline makes it positional without changing ordinary continuation text.
fn continue_line(line: &str) -> String {
    if line.starts_with('-') {
        format!("\n{line}")
    } else {
        line.to_owned()
    }
}

impl Harness {
    /// Whether `board` picks the run's id and hands it to the harness at
    /// the start (claude, `--session-id`), rather than reading the one the
    /// harness makes from the first line of its output (codex and agy:
    /// briefs 63 and 64, item 2, no flag sets it).
    pub fn picks_run_id(self) -> bool {
        matches!(self, Harness::Claude)
    }

    /// The arguments of an unattended worker run on `model` at `effort`
    /// (`None`: no flag). Its output is a line of JSON per event where the
    /// harness has that, so the run id is in the first line.
    ///
    /// A continue repeats the model and the effort: codex and agy fall back
    /// to their default model without them (briefs 63 and 64, item 3), and
    /// claude, which keeps them, takes the same flags, so every harness's
    /// continue is built the same way.
    pub(crate) fn work(
        self,
        model: &str,
        effort: Option<&str>,
        work: Work<'_>,
        board_root: &Path,
        state: &Path,
    ) -> Vec<OsString> {
        let home = env::home_dir();
        let env = WorkEnv {
            board_root,
            state,
            cwd: None,
            home: home.as_deref(),
            var: &|name| env::var_os(name),
        };
        self.work_with(model, effort, work, &env)
    }

    fn work_with(
        self,
        model: &str,
        effort: Option<&str>,
        work: Work<'_>,
        env: &WorkEnv<'_>,
    ) -> Vec<OsString> {
        let mut args = Vec::new();
        let mut arg = |word: &str| args.push(OsString::from(word));
        match self {
            // `my-run`'s Worker call (skill/my-run.SKILL.md): auto mode, a
            // JSON result, the session id ours.
            Harness::Claude => {
                arg("-p");
                if let Work::Continue { run, .. } = work {
                    arg("--resume");
                    arg(run);
                }
                arg("--model");
                arg(model);
                if let Some(effort) = effort {
                    arg("--effort");
                    arg(effort);
                }
                for word in ["--permission-mode", "auto", "--output-format", "json"] {
                    arg(word);
                }
                match work {
                    Work::Start { prompt, run } => {
                        if let Some(run) = run {
                            arg("--session-id");
                            arg(run);
                        }
                        arg(prompt);
                    }
                    Work::Continue { line, .. } => {
                        arg(&continue_line(line));
                    }
                }
            }
            // Brief 78: `--approve-for-me` selects workspace-write
            // and reviews requests to write protected Git metadata.
            // `--add-dir` failed on `board-data/.git` (Codex keeps
            // `.git` read-only inside a writable root); naming `.git`
            // directly in `sandbox_workspace_write.writable_roots`,
            // beside the board-data clone, each harness's state dir
            // and `<state>/board`, opens them inside the sandbox.
            // HTTPS Git and nested reviewers need network access.
            // `--approve-for-me` and `-c` overrides are exec options,
            // before `resume`.
            Harness::Codex => {
                let roots = codex_writable_roots(env);
                for word in [
                    "exec",
                    "--approve-for-me",
                    "-c",
                    "sandbox_workspace_write.network_access=true",
                    "-c",
                    &roots,
                ] {
                    arg(word);
                }
                if let Work::Continue { .. } = work {
                    arg("resume");
                }
                arg("-m");
                arg(model);
                if let Some(effort) = effort {
                    arg("-c");
                    arg(&format!("model_reasoning_effort={effort}"));
                }
                arg("--json");
                match work {
                    Work::Start { prompt, .. } => arg(prompt),
                    Work::Continue { run, line } => {
                        arg(run);
                        arg(&continue_line(line));
                    }
                }
            }
            // Explicit --mode auto checked eligibility before login on 1.5.25
            // (brief 89). On 1.5.27 both unsandboxed(board) forms were ignored.
            // The first sandboxed brief read needs the actual board clone
            // in the workspace (brief 112).
            // Brief 64, item 1; `stream-json`, as this brief's trial showed
            // its first line, `init`, carries the conversation id with `-p`
            // too, where `json` has it only in the object at the end.
            Harness::Agy => {
                arg("-p");
                match work {
                    Work::Start { prompt, .. } => arg(prompt),
                    Work::Continue { run, line } => {
                        arg(&continue_line(line));
                        arg("--conversation");
                        arg(run);
                    }
                }
                arg("--model");
                arg(model);
                if let Some(effort) = effort {
                    arg("--effort");
                    arg(effort);
                }
                arg("--add-dir");
                args.push(env.board_root.into());
                // Push policy is the owner's todo, not a harness permission boundary.
                args.extend(
                    [
                        "--settings",
                        r#"{"permissions":{"allow":["command(board)"]}}"#,
                        "--output-format",
                        "stream-json",
                    ]
                    .map(OsString::from),
                );
            }
        }
        args
    }

    /// The run id in the first line of a worker run's output, for a
    /// harness whose id `board` does not pick.
    pub(crate) fn run_id(self, first_line: &[u8]) -> Option<String> {
        let line: Value = serde_json::from_slice(first_line).ok()?;
        let id = match self {
            Harness::Claude => return None,
            Harness::Codex if line["type"] == "thread.started" => &line["thread_id"],
            Harness::Agy if line["event"] == "init" => &line["conversation_id"],
            Harness::Codex | Harness::Agy => return None,
        };
        id.as_str().filter(|id| !id.is_empty()).map(str::to_owned)
    }
}

/// Runs `program` with `args` in `cwd` to its end, its stdin empty, its
/// stdout copied to `out` and its stderr to `err`; `first_line` gets the
/// first line of its stdout while it still runs (or what it printed
/// before it ended without one). Gives how it ended, with why its output
/// was not copied whole if it was not, or why it did not start.
///
/// The harness ends with `board`, however `board` ends (a session stops a
/// run by ending `board run`): it is started by a shell that holds the
/// read end of a pipe whose only write end is `board`'s. When `board`
/// ends, by a signal it cannot catch too, the kernel closes that end, the
/// shell's read returns, and it ends the harness. The same on Linux and
/// macOS with nothing but `/bin/sh`. Rejected: Linux's parent-death signal
/// (not on macOS), a signal handler in `board` (none for SIGKILL), and a
/// process group (a session may end the one process alone).
pub(crate) fn work(
    program: &Path,
    args: &[OsString],
    cwd: &Path,
    mut out: File,
    err: File,
    first_line: &dyn Fn(&[u8]),
) -> Result<(ExitStatus, Option<io::Error>), String> {
    #[expect(
        clippy::disallowed_methods,
        reason = "a harness, never git: see the module"
    )]
    let mut command = Command::new("/bin/sh");
    let mut child = command
        .arg("-c")
        .arg(WATCH)
        .arg("sh")
        .arg(program)
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(err)
        .spawn()
        .map_err(|source| source.to_string())?;
    // Held, never written, until the shell has ended: its close is the
    // signal.
    let watch = child.stdin.take().expect("stdin was piped");
    let stdout = child.stdout.take().expect("stdout was piped");
    let (send, events) = mpsc::channel::<Event>();
    // The copy on a thread, so the output keeps going to its file while
    // the first line's caller writes the board, which may wait on the
    // remote; the wait on another, so the run's end is seen even while a
    // process the harness left behind still holds its stdout open.
    let copier = send.clone();
    thread::spawn(move || {
        let copied = (|| -> io::Result<()> {
            let mut reader = BufReader::new(stdout);
            let mut line = Vec::new();
            reader.read_until(b'\n', &mut line)?;
            out.write_all(&line)?;
            let _ = copier.send(Event::First(line));
            io::copy(&mut reader, &mut out)?;
            out.flush()
        })();
        let _ = copier.send(Event::Copied(copied));
    });
    thread::spawn(move || {
        let _ = send.send(Event::Ended(child.wait()));
    });
    let mut status = None;
    let mut copied = None;
    while status.is_none() || copied.is_none() {
        // Once the run has ended, the rest of its output gets a grace:
        // elapsed time is the subject here, as nothing announces that a
        // process the harness left will never close the pipe.
        let event = match status {
            None => events.recv().expect("the waiter sends the end"),
            Some(_) => match events.recv_timeout(GRACE) {
                Ok(event) => event,
                Err(_) => {
                    copied = Some(Err(io::Error::other(
                        "a process the harness left still holds its output open",
                    )));
                    break;
                }
            },
        };
        match event {
            Event::First(line) => first_line(line.trim_ascii_end()),
            Event::Ended(ended) => status = Some(ended.map_err(|source| source.to_string())),
            Event::Copied(result) => copied = Some(result),
        }
    }
    drop(watch);
    let status = status.expect("the loop ends after the end")?;
    Ok((status, copied.and_then(Result::err)))
}

/// How long the rest of a run's output is waited for once the run ended.
const GRACE: Duration = Duration::from_secs(1);

/// What the threads of [`work`] say.
enum Event {
    /// The first line of the harness's stdout, or what it printed before
    /// it ended without one.
    First(Vec<u8>),
    /// The shell, and so the harness, ended.
    Ended(io::Result<ExitStatus>),
    /// The output is copied whole, or why not.
    Copied(io::Result<()>),
}

/// The shell that starts a worker run: the harness in the background with
/// an empty stdin, a watcher that ends it when the pipe on the shell's
/// stdin closes, and the harness's exit status as the shell's. The watcher
/// gets the pipe as fd 3, as a background command's stdin is `/dev/null`;
/// the harness does not get it.
const WATCH: &str = r#"exec 3<&0
"$@" </dev/null 3<&- &
harness=$!
{ read -r _ <&3; kill -TERM "$harness" 2>/dev/null; } &
watcher=$!
exec 3<&-
wait "$harness"
status=$?
kill "$watcher" 2>/dev/null
exit "$status"
"#;

/// The git commands a one-off may run: what a review or an exploration of
/// a change reads.
const GIT_READS: [&str; 4] = ["git diff", "git log", "git show", "git status"];

/// A call of a harness: its arguments, after the command, and its stdin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Call {
    pub(crate) args: Vec<String>,
    pub(crate) stdin: Vec<u8>,
}

/// An answer, with a diagnostic to put on stderr when the harness also
/// reports a denied action, and the session to continue when one was kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Answer {
    pub(crate) text: String,
    pub(crate) note: Option<String>,
    pub(crate) session: Option<String>,
}

/// Why a one-off gave no answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failed {
    /// The command did not start, or could not be waited on.
    Start(String),
    /// The harness exited unsuccessfully or its output showed a failed turn.
    Exit(String),
    /// It ended well with nothing to say.
    Empty,
    /// It asked for an action outside what a one-off may do and was denied
    /// (agy), so its turn ended without an answer.
    Denied(String),
}

impl fmt::Display for Failed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Failed::Start(why) => write!(f, "did not start: {why}"),
            Failed::Exit(why) => f.write_str(why),
            Failed::Empty => f.write_str("an empty answer"),
            Failed::Denied(detail) => write!(f, "{detail}, so no answer"),
        }
    }
}

/// codex's answer from its `--json` events: the last agent message, as the
/// plain output prints the last message alone, and the thread to resume.
fn codex_answer(output: &Output) -> Result<Answer, Failed> {
    let stdout = String::from_utf8_lossy(&output.stdout);
    let (mut session, mut text, mut error) = (None, None, None);
    for event in stdout
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
    {
        let kind = event["type"].as_str().unwrap_or_default();
        let string = |value: &Value| value.as_str().map(str::to_owned);
        match kind {
            "thread.started" => session = string(&event["thread_id"]),
            "item.completed" if event["item"]["type"] == "agent_message" => {
                text = string(&event["item"]["text"]);
            }
            "error" => error = string(&event["message"]),
            "turn.failed" => error = string(&event["error"]["message"]).or(error),
            _ => {}
        }
    }
    if !output.status.success() {
        // The events are the output, so its last line is no reason: the
        // error event is, else what the harness said on stderr.
        let status = match output.status.code() {
            Some(code) => format!("exit {code}"),
            None => "killed".to_owned(),
        };
        let why = error.or_else(|| {
            String::from_utf8_lossy(&output.stderr)
                .lines()
                .rev()
                .find(|line| !line.trim().is_empty())
                .map(|line| line.trim().to_owned())
        });
        return Err(Failed::Exit(match why {
            Some(why) => format!("{status}: {why}"),
            None => status,
        }));
    }
    Ok(Answer {
        text: text.unwrap_or_default(),
        note: None,
        session: session.filter(|id| !id.is_empty()),
    })
}

/// agy's answer: `result.response` of the last line of its stream-json.
fn agy_answer(output: &Output) -> Result<Answer, Failed> {
    let stdout = String::from_utf8_lossy(&output.stdout);
    let last = stdout.lines().rev().find(|line| !line.trim().is_empty());
    let result = last
        .and_then(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|line| line["event"] == "result")
        .map(|line| line["result"].clone());
    let session = result.as_ref().and_then(|result| {
        result["conversation_id"]
            .as_str()
            .filter(|id| !id.is_empty())
            .map(str::to_owned)
    });
    let Some(result) = result else {
        return Err(Failed::Exit(if output.status.success() {
            "no result line in its output".to_owned()
        } else {
            exited(output)
        }));
    };
    if let Some(denied) = result["denied_actions"]
        .as_array()
        .filter(|denied| !denied.is_empty())
    {
        let detail = serde_json::to_string(denied).unwrap_or_else(|_| "[]".to_owned());
        let message = result["error"].as_str().unwrap_or("");
        let mut details = vec![format!("denied actions: {detail}")];
        if !message.is_empty() {
            details.push(format!("agy error: {}", diagnostic_string(message)));
        }
        let denied_actions = denied
            .iter()
            .filter_map(|action| action["action"].as_str())
            .collect::<Vec<_>>();
        let mut matched: Vec<(&str, Option<Value>)> = Vec::new();
        for name in denied_actions {
            if !matched.iter().any(|(found, _)| *found == name) {
                matched.push((name, None));
            }
        }
        // A denial ends agy's turn, so the latest active call for each
        // denied action name is the call whose arguments matter.
        for line in stdout.lines().rev() {
            let Ok(event) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            let step = &event["step_update"];
            if event["event"] != "step_update"
                || step["step_type"] != "tool"
                || step["state"] != "ACTIVE"
            {
                continue;
            }
            let Some(info) = step["tool_info"].as_object() else {
                continue;
            };
            let Some(name) = info.get("name").and_then(Value::as_str) else {
                continue;
            };
            if let Some((_, found)) = matched
                .iter_mut()
                .find(|(denied, found)| *denied == name && found.is_none())
            {
                *found = Some(Value::Object(info.clone()));
            }
            if matched.iter().all(|(_, found)| found.is_some()) {
                break;
            }
        }
        let tool_info: Vec<Value> = matched.into_iter().filter_map(|(_, found)| found).collect();
        if !tool_info.is_empty() {
            let tool_info = serde_json::to_string(&tool_info).unwrap_or_else(|_| "[]".to_owned());
            details.push(format!(
                "agy matching tool info (latest active call per denied action name): {tool_info}"
            ));
        }
        details.push(format!("agy result status: {}", result["status"]));
        details.push(format!("process exited with {}", output.status));
        if !output.stderr.is_empty() {
            details.push(format!("agy stderr: {}", diagnostic_bytes(&output.stderr)));
        }
        let mut note = String::new();
        for (index, detail) in details.iter().enumerate() {
            if index > 0 {
                note.push_str("; ");
            }
            append_one_line(&mut note, detail);
        }
        let response = result["response"].as_str().unwrap_or_default().to_owned();
        if response.trim().is_empty() {
            return Err(Failed::Denied(note));
        }
        return Ok(Answer {
            text: response,
            note: Some(note),
            session,
        });
    }
    if !output.status.success() || result["status"] != "SUCCESS" {
        let error = result["error"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| exited(output));
        return Err(Failed::Exit(error));
    }
    Ok(Answer {
        text: result["response"].as_str().unwrap_or_default().to_owned(),
        note: None,
        session,
    })
}

fn diagnostic_string(text: &str) -> String {
    serde_json::to_string(text).unwrap_or_else(|_| "\"<unavailable>\"".to_owned())
}

fn diagnostic_bytes(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(text) => diagnostic_string(text),
        Err(_) => {
            const HEX: &[u8; 16] = b"0123456789abcdef";
            let mut output = String::with_capacity(4 + bytes.len() * 2);
            output.push_str("hex:");
            for byte in bytes {
                output.push(HEX[(byte >> 4) as usize] as char);
                output.push(HEX[(byte & 0xf) as usize] as char);
            }
            output
        }
    }
}

/// Keeps harness diagnostics on the board's own stderr line structure.
fn append_one_line(output: &mut String, text: &str) {
    for character in text.chars() {
        if character == '\u{2028}' {
            output.push_str("\\u2028");
        } else if character == '\u{2029}' {
            output.push_str("\\u2029");
        } else if character.is_control() {
            const HEX: &[u8; 16] = b"0123456789abcdef";
            let code = character as u32;
            output.push_str("\\u");
            output.push(HEX[((code >> 12) & 0xf) as usize] as char);
            output.push(HEX[((code >> 8) & 0xf) as usize] as char);
            output.push(HEX[((code >> 4) & 0xf) as usize] as char);
            output.push(HEX[(code & 0xf) as usize] as char);
        } else {
            output.push(character);
        }
    }
}

/// The exit status and the last line the harness said: stdout first, where
/// claude puts its error, else stderr.
fn exited(output: &Output) -> String {
    let last = |bytes: &[u8]| {
        String::from_utf8_lossy(bytes)
            .lines()
            .rev()
            .find(|line| !line.trim().is_empty())
            .map(|line| line.trim().to_owned())
    };
    let status = match output.status.code() {
        Some(code) => format!("exit {code}"),
        None => "killed".to_owned(),
    };
    match last(&output.stdout).or_else(|| last(&output.stderr)) {
        Some(line) => format!("{status}: {line}"),
        None => status,
    }
}

/// Where `command` is on `path` (the `PATH`'s value), as a shell finds it:
/// the first directory with an executable file of that name. An empty
/// entry is skipped: it means the current directory, where a file of that
/// name is the repository's, not an installed harness.
pub(crate) fn find(command: &str, path: Option<&OsStr>) -> Option<PathBuf> {
    let path = path.map(OsString::from).unwrap_or_default();
    env::split_paths(&path)
        .filter(|dir| !dir.as_os_str().is_empty())
        .map(|dir| dir.join(command))
        .find(|file| {
            file.metadata()
                .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(harness: Harness, effort: Option<&str>) -> Vec<String> {
        harness.one_off("m1", effort, "p", None, Session::None).args
    }

    #[test]
    fn invalid_utf8_diagnostics_keep_distinct_bytes() {
        assert_eq!(diagnostic_bytes(&[0x80]), "hex:80");
        assert_eq!(diagnostic_bytes(&[0x81]), "hex:81");
        assert_eq!(diagnostic_bytes(b"valid"), "\"valid\"");
    }

    #[test]
    fn continue_lines_only_gain_a_newline_when_they_start_with_a_hyphen() {
        assert_eq!(continue_line("continue as before"), "continue as before");
        assert_eq!(continue_line("-flag-like"), "\n-flag-like");
    }

    #[test]
    fn codex_uses_the_same_automatic_approval_settings_on_start_and_resume() {
        let dir = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(dir.path()).unwrap();
        let board_data = root.join("board-data");
        let board_git = board_data.join(".git");
        let home = root.join("home");
        let claude = home.join(".claude");
        let codex = root.join("rel-codex");
        let agy = home.join(".gemini/antigravity-cli");
        let state = root.join("state");
        let board_state = state.join("board");
        for path in [&board_git, &claude, &codex, &agy, &board_state] {
            fs::create_dir_all(path).unwrap();
        }
        let var = |name: &str| match name {
            "CODEX_HOME" => Some(OsString::from("rel-codex")),
            _ => None,
        };
        let env = WorkEnv {
            board_root: Path::new("board-data"),
            state: &state,
            cwd: Some(&root),
            home: Some(&home),
            var: &var,
        };
        let expected_roots = format!(
            "sandbox_workspace_write.writable_roots=[{}]",
            [&board_data, &board_git, &claude, &codex, &agy, &board_state]
                .into_iter()
                .map(|path| toml_string(path.to_str().unwrap()))
                .collect::<Vec<_>>()
                .join(",")
        );
        let prefix = [
            "exec",
            "--approve-for-me",
            "-c",
            "sandbox_workspace_write.network_access=true",
            "-c",
            &expected_roots,
        ];
        let start = Work::Start {
            prompt: "build",
            run: None,
        };
        let resume = Work::Continue {
            run: "run-id",
            line: "continue",
        };
        assert_eq!(
            Harness::Codex.work_with("m", None, start, &env),
            [&prefix[..], &["-m", "m", "--json", "build"]].concat(),
        );
        assert_eq!(
            Harness::Codex.work_with("m", None, resume, &env),
            [
                &prefix[..],
                &["resume", "-m", "m", "--json", "run-id", "continue"],
            ]
            .concat(),
        );
    }

    #[test]
    fn codex_writable_roots_escapes_toml_and_omits_absent_and_non_dir_roots() {
        let dir = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(dir.path()).unwrap();
        let board_data = root.join(r#"board "q" \b"#);
        let board_git = board_data.join(".git");
        let home = root.join("home");
        let claude_real = root.join("custom-claude");
        let claude_link = root.join("claude-link");
        let state = root.join("state");
        let board_state = state.join("board");
        for path in [&board_git, &home, &claude_real, &board_state] {
            fs::create_dir_all(path).unwrap();
        }
        std::os::unix::fs::symlink(&claude_real, &claude_link).unwrap();
        // Absent `.gemini/antigravity-cli` (must not fall back to `home`) and
        // non-directory `CODEX_HOME` (bwrap panics on a file).
        let codex_file = root.join("codex-file");
        fs::write(&codex_file, "").unwrap();
        let var = |name: &str| match name {
            "CLAUDE_CONFIG_DIR" => Some(claude_link.as_os_str().to_owned()),
            "CODEX_HOME" => Some(codex_file.as_os_str().to_owned()),
            _ => None,
        };
        let env = WorkEnv {
            board_root: &board_data,
            state: &state,
            cwd: Some(&root),
            home: Some(&home),
            var: &var,
        };
        let roots = codex_writable_roots(&env);
        let expected = format!(
            "sandbox_workspace_write.writable_roots=[\"{0}/board \\\"q\\\" \\\\b\",\"{0}/board \\\"q\\\" \\\\b/.git\",{1},{2}]",
            root.display(),
            toml_string(claude_real.to_str().unwrap()),
            toml_string(board_state.to_str().unwrap()),
        );
        assert_eq!(roots, expected);
        assert!(!roots.contains(&format!("\"{}\"", home.display())));
        assert!(!roots.contains("codex-file"));
    }

    #[test]
    fn toml_string_escapes_quotes_backslashes_and_control_characters() {
        assert_eq!(
            toml_string("a\"b\\c\t\n\r\u{08}\u{0c}\x00\x7f"),
            r#""a\"b\\c\t\n\r\b\f\u0000\u007f""#,
        );
    }

    #[test]
    fn agy_adds_the_board_clone_and_board_permission_on_start_and_resume() {
        let suffix = [
            "--model",
            "m",
            "--effort",
            "low",
            "--add-dir",
            "board-data",
            "--settings",
            r#"{"permissions":{"allow":["command(board)"]}}"#,
            "--output-format",
            "stream-json",
        ];
        let start = Work::Start {
            prompt: "build",
            run: None,
        };
        let resume = Work::Continue {
            run: "run-id",
            line: "continue",
        };
        assert_eq!(
            Harness::Agy.work(
                "m",
                Some("low"),
                start,
                Path::new("board-data"),
                Path::new("state"),
            ),
            [&["-p", "build"][..], &suffix].concat(),
        );
        assert_eq!(
            Harness::Agy.work(
                "m",
                Some("low"),
                resume,
                Path::new("board-data"),
                Path::new("state"),
            ),
            [&["-p", "continue", "--conversation", "run-id"][..], &suffix].concat(),
        );
    }

    #[test]
    fn an_effort_of_the_default_leaves_its_flag_out() {
        for harness in Harness::ALL {
            let with = args(harness, Some("low"));
            let without = args(harness, None);
            assert_eq!(with.len(), without.len() + 2, "{harness:?}");
            assert!(with.iter().any(|arg| arg.contains("low")), "{harness:?}");
            assert!(
                !without.iter().any(|arg| arg.contains("effort")),
                "{harness:?}"
            );
        }
    }

    fn output(code: i32, stdout: &str, stderr: &str) -> Output {
        use std::os::unix::process::ExitStatusExt;
        Output {
            status: ExitStatus::from_raw(code << 8),
            stdout: stdout.as_bytes().to_vec(),
            stderr: stderr.as_bytes().to_vec(),
        }
    }

    #[test]
    fn codex_s_events_give_the_last_message_the_thread_and_the_error() {
        let events = concat!(
            r#"{"type":"thread.started","thread_id":"t-1"}"#,
            "\n",
            r#"{"type":"item.completed","item":{"type":"agent_message","text":"Reading."}}"#,
            "\n",
            r#"{"type":"item.completed","item":{"type":"command_execution","text":"ls"}}"#,
            "\n",
            r#"{"type":"item.completed","item":{"type":"agent_message","text":"No findings."}}"#,
            "\n",
        );
        let answer = codex_answer(&output(0, events, "noise")).unwrap();
        assert_eq!(
            (answer.text.as_str(), answer.session.as_deref()),
            ("No findings.", Some("t-1"))
        );
        // A thread with no message is an empty answer, not a kept session.
        let silent = output(0, r#"{"type":"thread.started","thread_id":"t-1"}"#, "");
        let start = Session::Start { picked: "unused" };
        assert_eq!(Harness::Codex.answer(&silent, start), Err(Failed::Empty));
        let failed = concat!(
            r#"{"type":"thread.started","thread_id":"t-1"}"#,
            "\n",
            r#"{"type":"error","message":"model not supported"}"#,
            "\n",
            r#"{"type":"turn.failed","error":{"message":"the turn failed"}}"#,
            "\n",
        );
        assert_eq!(
            codex_answer(&output(1, failed, "noise")),
            Err(Failed::Exit("exit 1: the turn failed".to_owned()))
        );
        assert_eq!(
            codex_answer(&output(1, "", "banner\nno rollout found\n")),
            Err(Failed::Exit("exit 1: no rollout found".to_owned()))
        );
    }

    #[test]
    fn a_session_is_dropped_from_the_answer_of_a_one_off_that_keeps_none() {
        let result = r#"{"event":"result","result":{"conversation_id":"c-1","status":"SUCCESS","response":"ok"}}"#;
        let ran = output(0, result, "");
        let session = |session| Harness::Agy.answer(&ran, session).unwrap().session;
        assert_eq!(session(Session::None), None);
        assert_eq!(
            session(Session::Start { picked: "unused" }).as_deref(),
            Some("c-1")
        );
    }

    #[test]
    fn agy_one_off_allows_reading_only_head_in_its_session_rule() {
        assert_eq!(
            Harness::Agy
                .one_off("m", None, "review", None, Session::None)
                .args,
            [
                "--input-format",
                "stream-json",
                "--output-format",
                "stream-json",
                "--model",
                "m",
                "--settings",
                r#"{"permissions":{"allow":["read_file(.git/HEAD)"]}}"#,
            ]
        );
    }

    #[test]
    fn agy_s_prompt_is_one_json_line_whatever_it_holds() {
        let prompt = "two\nlines with \"quotes\" and 'these'";
        let stdin = Harness::Agy
            .one_off("m", None, prompt, None, Session::None)
            .stdin;
        let text = String::from_utf8(stdin).unwrap();
        assert_eq!(text.matches('\n').count(), 1);
        let line: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(line["event"], "user");
        assert_eq!(
            line["message"]["content"],
            format!("{AGY_READ_ONLY_LINE}\n\n{prompt}")
        );
    }

    #[test]
    fn a_harness_is_found_only_as_an_executable_file_on_the_path() {
        let dir = tempfile::tempdir().unwrap();
        let (bin, other) = (dir.path().join("bin"), dir.path().join("other"));
        for dir in [&bin, &other] {
            std::fs::create_dir(dir).unwrap();
        }
        std::fs::write(bin.join("codex"), "").unwrap();
        std::fs::create_dir(bin.join("agy")).unwrap();
        let claude = other.join("claude");
        std::fs::write(&claude, "").unwrap();
        std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
        let path = env::join_paths([&bin, &other]).unwrap();
        // Not executable, a directory, and the one that is.
        assert_eq!(find("codex", Some(&path)), None);
        assert_eq!(find("agy", Some(&path)), None);
        assert_eq!(find("claude", Some(&path)), Some(claude));
        assert_eq!(find("claude", None), None);
    }
}
