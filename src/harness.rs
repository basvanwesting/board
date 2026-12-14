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
        // Lets binary integration tests count the probes, which leave no
        // trace of their own (brief 133).
        #[cfg(debug_assertions)]
        if let Some(log) = env::var_os("BOARD_TEST_PROBE_LOG") {
            let _ = File::options()
                .append(true)
                .create(true)
                .open(log)
                .and_then(|mut log| writeln!(log, "{}", self.command()));
        }
        if !writable(&dir) {
            return Err(Unavailable::State(dir));
        }
        Ok(program)
    }

    fn state_dir(self) -> PathBuf {
        // Codex 0.174.0 documents CODEX_HOME, Claude Code 2.1.337
        // documents CLAUDE_CONFIG_DIR. Agy 1.5.25 uses HOME for its
        // documented app-data directory, including the agentapi helper
        // (brief 102); there is no documented directory override.
        let (override_var, default_rel) = match self {
            Self::Codex => (Some("CODEX_HOME"), ".codex"),
            Self::Claude => (Some("CLAUDE_CONFIG_DIR"), ".claude"),
            Self::Agy => (None, ".gemini/antigravity-cli"),
        };
        override_var
            .and_then(env::var_os)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .or_else(|| env::home_dir().map(|home| home.join(default_rel)))
            .unwrap_or_else(|| PathBuf::from(default_rel))
    }

    /// Reapply the role's permissions on every turn, including a review
    /// without a session. Only the build reviewer has an idle checkout in
    /// which to run checks. Whether it keeps a session is independent.
    fn one_off(
        self,
        model: &str,
        effort: Option<&str>,
        prompt: &str,
        session: Session<'_>,
        access: Access<'_>,
    ) -> Call {
        let mut args = Vec::new();
        let mut arg = |word: &str| args.push(OsString::from(word));
        match self {
            Harness::Claude => {
                for word in ["-p", "--model", model] {
                    arg(word);
                }
                if let Some(effort) = effort {
                    arg("--effort");
                    arg(effort);
                }
                if access == Access::Read {
                    // Auto handles legitimate Git and Board reads without
                    // command rules. Keep the tool set needed for inspection
                    // and delegation (brief 140).
                    for word in [
                        "--restricted",
                        "--tools",
                        "Read,Grep,Glob,Bash,Agent",
                        "--strict-mcp-config",
                        "--permission-mode",
                        "auto",
                        "--add-dir",
                        "/",
                    ] {
                        arg(word);
                    }
                } else {
                    for word in CLAUDE_WRITE_FLAGS {
                        arg(word);
                    }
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
                // A structured result tells an error turn and denied calls
                // from an answer, which text output cannot (brief 133).
                for word in ["--output-format", "json"] {
                    arg(word);
                }
            }
            // Brief 63, item 5: the reader sandbox refuses a write; `--ephemeral`
            // keeps no session file; `-` reads the prompt from stdin; the
            // last message alone on stdout.
            //
            // A kept session leaves `--ephemeral` out and asks for
            // `--json`: only the events name the thread to resume, so the
            // answer is read from them (`codex_answer`). `resume` takes no
            // `-s` or `--approve-for-me`: sandbox and approval flags are exec
            // options, before `resume`, and held in resumed turns (briefs 115, 119).
            Harness::Codex => {
                args.push(OsString::from("exec"));
                let model_and_effort = |args: &mut Vec<OsString>| {
                    args.push(OsString::from("-m"));
                    args.push(OsString::from(model));
                    if let Some(effort) = effort {
                        args.push(OsString::from("-c"));
                        args.push(OsString::from(format!("model_reasoning_effort={effort}")));
                    }
                };
                match access {
                    Access::Read => match session {
                        Session::None => {
                            model_and_effort(&mut args);
                            for word in ["-s", "read-only", "--ephemeral", "--skip-git-repo-check"]
                            {
                                args.push(OsString::from(word));
                            }
                        }
                        Session::Start { .. } => {
                            model_and_effort(&mut args);
                            for word in ["-s", "read-only", "--skip-git-repo-check", "--json"] {
                                args.push(OsString::from(word));
                            }
                        }
                        Session::Continue(id) => {
                            for word in ["-s", "read-only", "--skip-git-repo-check", "resume"] {
                                args.push(OsString::from(word));
                            }
                            model_and_effort(&mut args);
                            args.push(OsString::from("--json"));
                            args.push(OsString::from(id));
                        }
                    },
                    Access::Write { .. } => {
                        push_codex_write_flags(&mut args);
                        match session {
                            Session::None => {
                                model_and_effort(&mut args);
                                for word in ["--ephemeral", "--skip-git-repo-check"] {
                                    args.push(OsString::from(word));
                                }
                            }
                            Session::Start { .. } => {
                                model_and_effort(&mut args);
                                for word in ["--skip-git-repo-check", "--json"] {
                                    args.push(OsString::from(word));
                                }
                            }
                            Session::Continue(id) => {
                                for word in ["--skip-git-repo-check", "resume"] {
                                    args.push(OsString::from(word));
                                }
                                model_and_effort(&mut args);
                                args.push(OsString::from("--json"));
                                args.push(OsString::from(id));
                            }
                        }
                    }
                }
                args.push(OsString::from("-"));
            }
            // Let agy select the headless mode after login. In 1.5.25,
            // explicit --mode auto checks eligibility too early.
            // A directory read_file rule is recursive in 1.5.27. Adding
            // a workspace root would also extend workspace edit permissions.
            // The stream-json input line needs stream-json output.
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
                match access {
                    Access::Read => {
                        arg("--settings");
                        arg(r#"{"permissions":{"allow":["read_file(/)"]}}"#);
                    }
                    Access::Write { board_root } => {
                        push_agy_write_flags(&mut args, board_root);
                    }
                }
            }
        }
        // Read turns can overlap a worker. State the collision boundary even
        // when the harness also enforces it (brief 140).
        let content = match access {
            Access::Read => format!("{READ_ONLY_LINE}\n\n{prompt}"),
            Access::Write { .. } => prompt.to_owned(),
        };
        let stdin = match self {
            Harness::Claude | Harness::Codex => content.into_bytes(),
            Harness::Agy => {
                let line = json!({
                    "event": "user",
                    "message": {"role": "user", "content": content},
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
        let plain = || {
            if !output.status.success() {
                return Err(Failed::Exit(exited(output)));
            }
            Ok(Answer {
                text: String::from_utf8_lossy(&output.stdout).into_owned(),
                note: None,
                session: None,
            })
        };
        let mut answer = match (self, session) {
            (Harness::Codex, Session::None) => plain()?,
            (Harness::Claude, Session::None) => claude_answer(output, None)?,
            (Harness::Claude, Session::Start { picked: id } | Session::Continue(id)) => {
                claude_answer(output, Some(id))?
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
        let call = self.one_off(ask.model, ask.effort, ask.prompt, session, ask.access);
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
    pub(crate) session: Session<'a>,
    pub(crate) access: Access<'a>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Access<'a> {
    Read,
    /// The builder waits for the review. Checks may write artifacts, so
    /// use worker permissions and put the tracked-file limit in the prompt.
    Write {
        board_root: &'a Path,
    },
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

#[derive(Debug, Clone)]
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
            Ok(_) => return probe_write(parent).is_ok(),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(_) => return false,
        }
    }
    false
}

/// Creates and removes a file in `dir`: whether this process may write
/// there, as the file system answers it, and why not.
pub(crate) fn probe_write(dir: &Path) -> io::Result<()> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    loop {
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let probe = dir.join(format!(".board-write-{}-{number}", std::process::id()));
        match File::options().write(true).create_new(true).open(&probe) {
            Ok(_) => return fs::remove_file(probe),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
}

/// A prompt-level net against writes colliding with a worker in this checkout.
const READ_ONLY_LINE: &str = "This is a read-only one-off: change no files and make no commits, since a worker may be building in this checkout.";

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

/// Appends the Codex worker/build-review exec options (`--approve-for-me`
/// and network access) before `resume` or `-m`.
///
/// Owner, 2026-12-11 (talk t51, brief 136): "any danger/dangerous flag is a
/// smell". Codex runs under automatic approval review (`--approve-for-me`,
/// workspace-write sandbox) instead of `danger-full-access`. Live trial on
/// Codex 0.175.0 (2026-12-14, brief 146) verified all five worker/reviewer
/// write surfaces (clone and linked-worktree commits, `BOARD_ROOT/.git`
/// pushes, `board review` harness state-dir probes with stub reviewers,
/// `<state>/board` review session records, and resumed sessions) succeed via
/// `--approve-for-me` escalation retries without `-c
/// sandbox_workspace_write.writable_roots=...`: each out-of-workspace write
/// is refused on its first sandboxed attempt (exit 128 on `.git`, exit 5 on
/// `board`) and succeeds on approval-review retry, leaving the user's own
/// `~/.codex/config.toml` `writable_roots` intact.
fn push_codex_write_flags(args: &mut Vec<OsString>) {
    for word in [
        "--approve-for-me",
        "-c",
        "sandbox_workspace_write.network_access=true",
    ] {
        args.push(OsString::from(word));
    }
}

fn push_agy_write_flags(args: &mut Vec<OsString>, board_root: &Path) {
    // The board-data clone is needed in the shell sandbox (brief 112).
    // Recursive file rules work independently of Auto's command review.
    args.extend([
        OsString::from("--add-dir"),
        board_root.into(),
        OsString::from("--settings"),
        OsString::from(AGY_WRITE_SETTINGS),
    ]);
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
    ) -> Vec<OsString> {
        let mut args = Vec::new();
        let mut arg = |word: &str| args.push(OsString::from(word));
        match self {
            // Auto mode and the session id ours. `stream-json` (which
            // `-p` takes only with `--verbose`) writes each event as it
            // happens, so the `.out` grows during the run and keeps the
            // tool history, as the other two harnesses' do; its last line is
            // the result `run_denial` reads (brief 133).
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
                for word in CLAUDE_WRITE_FLAGS {
                    arg(word);
                }
                for word in ["--output-format", "stream-json", "--verbose"] {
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
            // Brief 78, 136 & 146: `--approve-for-me` selects workspace-write
            // with automatic approval review; network access stays enabled and
            // escalations outside the workspace go through automatic approval
            // review (plus any user `~/.codex/config.toml` roots). All are
            // exec options, before `resume`.
            Harness::Codex => {
                args.push(OsString::from("exec"));
                push_codex_write_flags(&mut args);
                if let Work::Continue { .. } = work {
                    args.push(OsString::from("resume"));
                }
                args.push(OsString::from("-m"));
                args.push(OsString::from(model));
                if let Some(effort) = effort {
                    args.push(OsString::from("-c"));
                    args.push(OsString::from(format!("model_reasoning_effort={effort}")));
                }
                args.push(OsString::from("--json"));
                match work {
                    Work::Start { prompt, .. } => args.push(OsString::from(prompt)),
                    Work::Continue { run, line } => {
                        args.push(OsString::from(run));
                        args.push(OsString::from(continue_line(line)));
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
                push_agy_write_flags(&mut args, board_root);
                args.extend(["--output-format", "stream-json"].map(OsString::from));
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

    /// The calls a finished worker run was denied, from its `.out` file's
    /// result line, on one line: Agy's `denied_actions` action names and
    /// Claude's `permission_denials` with path or command when shown; Codex
    /// records none.
    pub(crate) fn run_denial(self, out: Option<&Path>) -> Option<Denial> {
        let read = || fs::read(out?).ok();
        let line = match self {
            Harness::Agy => agy_run_denial(&String::from_utf8_lossy(&read()?)),
            Harness::Claude => {
                claude_denied_calls(&claude_result(&String::from_utf8_lossy(&read()?))?)
                    .map(|calls| format!("denied: {calls}"))
            }
            Harness::Codex => None,
        }?;
        Some(Denial {
            line,
            ends_turn: self == Harness::Agy,
        })
    }
}

/// The calls a worker run was denied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Denial {
    /// `denied: …`, for the status line or a note.
    pub(crate) line: String,
    /// Agy's denial ends its turn, so a continue of that session would
    /// meet the same denial. Claude's turn goes on after a denied call
    /// (auto mode), so the denial is no reason the run stalled (brief 133).
    pub(crate) ends_turn: bool,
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

// Claude Auto could read outside the checkout with Read without adding a
// workspace in the brief 140 build-review trial.
const CLAUDE_WRITE_FLAGS: [&str; 2] = ["--permission-mode", "auto"];
const AGY_WRITE_SETTINGS: &str =
    r#"{"permissions":{"allow":["command(board)","read_file(/)","write_file(/)"]}}"#;

/// A call of a harness: its arguments, after the command, and its stdin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Call {
    pub(crate) args: Vec<OsString>,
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
        let status = status_word(output);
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

/// The `result` object of claude's output: the one line of `json`, or the
/// last line of `stream-json`, which is the same object.
fn claude_result(stdout: &str) -> Option<Value> {
    let last = stdout.lines().rev().find(|line| !line.trim().is_empty())?;
    serde_json::from_str::<Value>(last)
        .ok()
        .filter(|line| line["type"] == "result")
}

/// The calls a claude turn was denied, on one line: each tool with the
/// command or path it was called on, from the result's
/// `permission_denials` (Claude Code 2.1.340: `tool_name` and
/// `tool_input`).
fn claude_denied_calls(result: &Value) -> Option<String> {
    let denials = result["permission_denials"]
        .as_array()
        .filter(|denials| !denials.is_empty())?;
    let mut line = String::new();
    for (index, denial) in denials.iter().enumerate() {
        if index > 0 {
            line.push_str(", ");
        }
        append_one_line(&mut line, denial["tool_name"].as_str().unwrap_or("?"));
        let input = &denial["tool_input"];
        if let Some(target) = ["command", "file_path", "path", "pattern"]
            .into_iter()
            .find_map(|key| input[key].as_str())
            .filter(|target| !target.is_empty())
        {
            line.push('(');
            append_bounded_one_line(&mut line, target, MAX_DENIED_TARGET_CHARS);
            line.push(')');
        }
    }
    Some(line)
}

/// claude's answer from its `--output-format json` result.
///
/// A result that says it is an error is a failure whatever the exit
/// status, and is checked before the denials: its text is an error
/// message, not an answer. An unknown model gives `is_error` with subtype
/// `success`; a turn cut off gives `error_max_turns` (Claude Code
/// 2.1.340). A turn that ended on denied calls returns its text with a
/// note naming them, as agy's does; without text it is a denial.
fn claude_answer(output: &Output, session: Option<&str>) -> Result<Answer, Failed> {
    let stdout = String::from_utf8_lossy(&output.stdout);
    let Some(result) = claude_result(&stdout) else {
        return Err(Failed::Exit(if output.status.success() {
            "no result line in its output".to_owned()
        } else {
            exited(output)
        }));
    };
    let text = result["result"].as_str().unwrap_or_default();
    if result["is_error"] != false || result["subtype"] != "success" || !output.status.success() {
        // The subtype says why a turn was cut off; `success` says nothing.
        let mut why = format!("{}: ", status_word(output));
        let subtype = result["subtype"]
            .as_str()
            .filter(|subtype| *subtype != "success");
        match (subtype, text.trim()) {
            (Some(subtype), "") => append_one_line(&mut why, subtype),
            (Some(subtype), text) => append_one_line(&mut why, &format!("{subtype}: {text}")),
            (None, "") => why.push_str("an error result"),
            (None, text) => append_one_line(&mut why, text),
        }
        return Err(Failed::Exit(why));
    }
    let note = claude_denied_calls(&result).map(|calls| format!("denied calls: {calls}"));
    if text.trim().is_empty()
        && let Some(note) = note
    {
        return Err(Failed::Denied(note));
    }
    Ok(Answer {
        text: text.to_owned(),
        note,
        session: session.map(str::to_owned),
    })
}

/// The `result` object from the last non-empty line of Agy's stream-json.
fn agy_result(stdout: &str) -> Option<Value> {
    let last = stdout.lines().rev().find(|line| !line.trim().is_empty())?;
    serde_json::from_str::<Value>(last)
        .ok()
        .filter(|line| line["event"] == "result")
        .map(|line| line["result"].clone())
}

/// Distinct non-empty `action` names from Agy's result-line `denied_actions`,
/// falling back to compact JSON of `denied` when no string `action` names
/// exist. Reads the result line alone without scraping `step_update` events
/// (brief 146).
fn agy_denied_actions(denied: &[Value]) -> String {
    let mut names: Vec<&str> = Vec::new();
    for name in denied
        .iter()
        .filter_map(|action| action["action"].as_str())
        .filter(|name| !name.is_empty())
    {
        if !names.contains(&name) {
            names.push(name);
        }
    }
    let mut out = String::new();
    if names.is_empty() {
        let raw = serde_json::to_string(denied).unwrap_or_else(|_| "[]".to_owned());
        append_one_line(&mut out, &raw);
    } else {
        for (index, name) in names.iter().enumerate() {
            if index > 0 {
                out.push_str(", ");
            }
            append_one_line(&mut out, name);
        }
    }
    out
}

/// Caps long denied commands (such as multi-line heredocs) in `board run`'s
/// one-line status output while keeping ordinary paths and commands whole.
const MAX_DENIED_TARGET_CHARS: usize = 200;

fn append_bounded_one_line(output: &mut String, text: &str, max_chars: usize) {
    let mut chars = text.chars();
    for character in chars.by_ref().take(max_chars) {
        let mut buf = [0u8; 4];
        append_one_line(output, character.encode_utf8(&mut buf));
    }
    if chars.next().is_some() {
        output.push('…');
    }
}

fn agy_run_denial(stdout: &str) -> Option<String> {
    let result = agy_result(stdout)?;
    let denied = result["denied_actions"]
        .as_array()
        .filter(|denied| !denied.is_empty())?;
    Some(format!("denied: {}", agy_denied_actions(denied)))
}

/// agy's answer: `result.response` of the last line of its stream-json.
fn agy_answer(output: &Output) -> Result<Answer, Failed> {
    let stdout = String::from_utf8_lossy(&output.stdout);
    let result = agy_result(&stdout);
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
        let message = result["error"].as_str().unwrap_or("");
        let mut details = vec![format!("denied actions: {}", agy_denied_actions(denied))];
        if !message.is_empty() {
            details.push(format!("agy error: {}", diagnostic_string(message)));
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
    let status = status_word(output);
    match last(&output.stdout).or_else(|| last(&output.stderr)) {
        Some(line) => format!("{status}: {line}"),
        None => status,
    }
}

/// How the harness ended: `exit <n>`, or `killed` by a signal.
fn status_word(output: &Output) -> String {
    match output.status.code() {
        Some(code) => format!("exit {code}"),
        None => "killed".to_owned(),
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
        harness
            .one_off("m1", effort, "p", Session::None, Access::Read)
            .args
            .into_iter()
            .map(|arg| arg.into_string().unwrap())
            .collect()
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
    fn worker_permissions_apply_on_start_and_continue() {
        let board_root = Path::new("/board-data");
        let prefix = [
            "exec",
            "--approve-for-me",
            "-c",
            "sandbox_workspace_write.network_access=true",
        ];
        let start = Work::Start {
            prompt: "build",
            run: None,
        };
        let resume = Work::Continue {
            run: "id",
            line: "continue",
        };
        assert_eq!(
            Harness::Codex.work("m", None, start, board_root),
            [&prefix[..], &["-m", "m", "--json", "build"]].concat(),
        );
        assert_eq!(
            Harness::Codex.work("m", None, resume, board_root),
            [
                &prefix[..],
                &["resume", "-m", "m", "--json", "id", "continue"]
            ]
            .concat(),
        );
        for turn in [start, resume] {
            assert!(
                Harness::Claude
                    .work("m", None, turn, board_root)
                    .windows(2)
                    .any(|p| p == ["--permission-mode", "auto"])
            );
            let agy_args = Harness::Agy.work("m", None, turn, board_root);
            let settings = agy_args.windows(2).find(|p| p[0] == "--settings").unwrap();
            assert_eq!(
                serde_json::from_str::<Value>(settings[1].to_str().unwrap()).unwrap(),
                json!({"permissions":{"allow":["command(board)", "read_file(/)", "write_file(/)"]}})
            );
        }
    }

    #[test]
    fn write_one_offs_and_workers_pass_the_same_permission_arguments() {
        let board_root = Path::new("/board-data");
        // Strip the transport, model and session arguments on each side so
        // the comparison includes the entire permission argument list.
        for harness in Harness::ALL {
            let worker = harness.work(
                "m",
                None,
                Work::Start {
                    prompt: "task",
                    run: None,
                },
                board_root,
            );
            let review = harness
                .one_off(
                    "m",
                    None,
                    "task",
                    Session::None,
                    Access::Write { board_root },
                )
                .args;
            let (worker_permissions, review_permissions) = match harness {
                Harness::Claude => (&worker[3..worker.len() - 4], &review[3..review.len() - 3]),
                Harness::Codex => (&worker[1..worker.len() - 4], &review[1..review.len() - 5]),
                Harness::Agy => (&worker[4..worker.len() - 2], &review[6..]),
            };
            assert!(!worker_permissions.is_empty(), "{harness:?}");
            assert_eq!(worker_permissions, review_permissions, "{harness:?}");
        }
    }

    #[test]
    fn one_off_permissions_are_independent_of_session_lifetime() {
        let board = Path::new("/fixture board");
        let codex_write = [
            "exec",
            "--approve-for-me",
            "-c",
            "sandbox_workspace_write.network_access=true",
        ];
        for session in [
            Session::None,
            Session::Start { picked: "id" },
            Session::Continue("id"),
        ] {
            for access in [Access::Read, Access::Write { board_root: board }] {
                let reader = access == Access::Read;
                let call = |harness: Harness| harness.one_off("m", None, "task", session, access);
                let expected_prompt = if reader {
                    format!("{READ_ONLY_LINE}\n\ntask")
                } else {
                    "task".to_owned()
                };
                let claude = call(Harness::Claude);
                assert!(
                    claude
                        .args
                        .windows(2)
                        .any(|p| p == ["--permission-mode", "auto"])
                );
                for flag in ["--restricted", "--strict-mcp-config", "--tools"] {
                    assert_eq!(claude.args.contains(&OsString::from(flag)), reader);
                }
                for removed in ["--allowedTools", "--disallowedTools"] {
                    assert!(!claude.args.contains(&OsString::from(removed)));
                }
                assert_eq!(
                    claude
                        .args
                        .iter()
                        .filter(|arg| *arg == "--permission-mode")
                        .count(),
                    1
                );
                assert_eq!(claude.stdin, expected_prompt.as_bytes());
                let codex = call(Harness::Codex);
                assert_eq!(codex.stdin, expected_prompt.as_bytes());
                let codex = codex.args;
                if reader {
                    assert!(codex.windows(2).any(|p| p == ["-s", "read-only"]));
                    assert!(!codex.contains(&OsString::from("--approve-for-me")));
                } else {
                    assert_eq!(codex[..codex_write.len()], codex_write);
                    assert!(
                        !codex
                            .iter()
                            .any(|arg| arg.to_string_lossy().contains("writable_roots")),
                        "{codex:?}"
                    );
                    if let Session::Continue(_) = session {
                        let resume_at = codex
                            .iter()
                            .position(|arg| arg == "resume")
                            .expect("resume subcommand");
                        assert!(resume_at >= codex_write.len(), "{codex:?}");
                    }
                }
                let agy = call(Harness::Agy);
                assert_eq!(
                    agy.args
                        .windows(2)
                        .any(|p| p == [OsStr::new("--add-dir"), board.as_os_str()]),
                    !reader
                );
                let settings = agy.args.windows(2).find(|p| p[0] == "--settings").unwrap();
                let expected = if reader {
                    json!(["read_file(/)"])
                } else {
                    json!(["command(board)", "read_file(/)", "write_file(/)"])
                };
                assert_eq!(
                    serde_json::from_str::<Value>(settings[1].to_str().unwrap()).unwrap()["permissions"]
                        ["allow"],
                    expected
                );
                assert_eq!(
                    serde_json::from_slice::<Value>(&agy.stdin).unwrap()["message"]["content"],
                    expected_prompt
                );
            }
        }
    }

    /// Owner, 2026-12-11 (talk t51, brief 136): "any danger/dangerous flag is a
    /// smell." Check every role, session mode and harness so no option or
    /// option value board passes can reintroduce a `danger` flag or mode.
    #[test]
    fn no_argument_for_any_role_on_any_harness_contains_danger() {
        let board_root = Path::new("/board-data");
        let assert_no_danger = |label: &str, args: &[OsString], data: Option<&str>| {
            let mut stripped = false;
            for arg in args {
                if let Some(expected) = data
                    && !stripped
                    && arg == expected
                {
                    stripped = true;
                    continue;
                }
                let text = arg.to_string_lossy();
                assert!(
                    !text.to_ascii_lowercase().contains("danger"),
                    "{label}: argument {text:?} contains `danger` in {args:?}"
                );
            }
            if let Some(expected) = data {
                assert!(
                    stripped,
                    "{label}: expected data argument {expected:?} in {args:?}"
                );
            }
        };

        for harness in Harness::ALL {
            for effort in [None, Some("low")] {
                for (name, work, data) in [
                    (
                        "work-start-no-run",
                        Work::Start {
                            prompt: "danger-prompt-data",
                            run: None,
                        },
                        "danger-prompt-data",
                    ),
                    (
                        "work-start-with-run",
                        Work::Start {
                            prompt: "danger-prompt-data",
                            run: Some("run-1"),
                        },
                        "danger-prompt-data",
                    ),
                    (
                        "work-continue",
                        Work::Continue {
                            run: "run-1",
                            line: "danger-continue-data",
                        },
                        "danger-continue-data",
                    ),
                    (
                        "work-continue-hyphen",
                        Work::Continue {
                            run: "run-1",
                            line: "-danger-flag-data",
                        },
                        "\n-danger-flag-data",
                    ),
                ] {
                    let args = harness.work("m", effort, work, board_root);
                    assert_no_danger(&format!("{harness:?}/{name}/{effort:?}"), &args, Some(data));
                }

                for session in [
                    Session::None,
                    Session::Start { picked: "sess-1" },
                    Session::Continue("sess-1"),
                ] {
                    for access in [Access::Read, Access::Write { board_root }] {
                        let call =
                            harness.one_off("m", effort, "danger-prompt-on-stdin", session, access);
                        assert_no_danger(
                            &format!("{harness:?}/{access:?}/{session:?}/{effort:?}"),
                            &call.args,
                            None,
                        );
                    }
                }
            }
        }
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

    /// Shapes from Claude Code 2.1.340's `--output-format json` (brief 133).
    #[test]
    fn claude_s_result_gives_the_text_the_denials_and_errors_whatever_the_exit() {
        let denial = r#"[{"tool_name":"Bash","tool_use_id":"toolu_1","tool_input":{"command":"touch x.txt","description":"Create"}},{"tool_name":"Edit","tool_input":{"file_path":"/p/f"}}]"#;
        let result = |fields: &str| format!(r#"{{"type":"result",{fields}}}"#);
        let ok = |text: &str, denials: &str| {
            result(&format!(
                r#""subtype":"success","is_error":false,"result":{},"permission_denials":{denials}"#,
                serde_json::to_string(text).unwrap()
            ))
        };
        let start = Session::Start { picked: "s-1" };
        let answer = Harness::Claude
            .answer(&output(0, &ok("No findings.", "[]"), "noise"), start)
            .unwrap();
        assert_eq!(
            (answer.text.as_str(), answer.note, answer.session.as_deref()),
            ("No findings.", None, Some("s-1"))
        );
        let denied = Harness::Claude
            .answer(&output(0, &ok("Partial.", denial), ""), Session::None)
            .unwrap();
        assert_eq!(
            (denied.text.as_str(), denied.note.as_deref(), denied.session),
            (
                "Partial.",
                Some("denied calls: Bash(touch x.txt), Edit(/p/f)"),
                None
            )
        );
        assert_eq!(
            Harness::Claude.answer(&output(0, &ok("", denial), ""), Session::None),
            Err(Failed::Denied(
                "denied calls: Bash(touch x.txt), Edit(/p/f)".to_owned()
            ))
        );
        assert_eq!(
            Harness::Claude.answer(&output(0, &ok(" ", "[]"), ""), Session::None),
            Err(Failed::Empty)
        );
        // An error result is a failure before its denials, at exit 0 too.
        for (fields, code, why) in [
            (
                r#""subtype":"success","is_error":true,"result":"There's an issue with the selected model (x).""#,
                1,
                "exit 1: There's an issue with the selected model (x).",
            ),
            (
                r#""subtype":"success","is_error":true,"result":"Failed to authenticate.","permission_denials":[{"tool_name":"Bash"}]"#,
                0,
                "exit 0: Failed to authenticate.",
            ),
            (
                r#""subtype":"error_max_turns","is_error":false,"result":"Half a review""#,
                0,
                "exit 0: error_max_turns: Half a review",
            ),
            (
                r#""subtype":"error_during_execution","is_error":true"#,
                0,
                "exit 0: error_during_execution",
            ),
            (
                r#""subtype":"success","is_error":false,"result":"Looks right.""#,
                1,
                "exit 1: Looks right.",
            ),
        ] {
            assert_eq!(
                Harness::Claude.answer(&output(code, &result(fields), ""), Session::None),
                Err(Failed::Exit(why.to_owned())),
                "{fields}"
            );
        }
        // No result line: the last line it said, as text output gave.
        assert_eq!(
            Harness::Claude.answer(&output(1, "", "banner\nexpired\n"), Session::None),
            Err(Failed::Exit("exit 1: expired".to_owned()))
        );
        assert_eq!(
            Harness::Claude.answer(&output(0, "Looks right.\n", ""), Session::None),
            Err(Failed::Exit("no result line in its output".to_owned()))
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
    fn agy_denials_report_result_action_names_without_scanning_step_updates() {
        let stream = concat!(
            r#"{"event":"init","conversation_id":"c-1"}"#,
            "\n",
            r#"{"event":"step_update","step_update":{"state":"ACTIVE","step_type":"tool","tool_info":{"name":"read_file","parameters":{"Path":"/outside/secret"}}}}"#,
            "\n",
            r#"{"event":"step_update","step_update":{"state":"ACTIVE","step_type":"tool","tool_info":{"name":"edit_file","parameters":{"Path":".git/info/exclude"}}}}"#,
            "\n",
            r#"{"event":"step_update","step_update":{"state":"ACTIVE","step_type":"tool","tool_info":{"name":"run_command","parameters":{"CommandLine":"git push\n--force"}}}}"#,
            "\n",
            r#"{"event":"result","result":{"status":"SUCCESS","response":"","denied_actions":[{"action":"read_file"},{"action":"write_file"},{"action":"command"},{"action":"read_file"}]}}"#,
            "\n",
        );
        assert_eq!(
            agy_run_denial(stream).as_deref(),
            Some("denied: read_file, write_file, command")
        );
        let Err(Failed::Denied(note)) = agy_answer(&output(0, stream, "")) else {
            panic!("expected Denied");
        };
        assert_eq!(
            note,
            r#"denied actions: read_file, write_file, command; agy result status: "SUCCESS"; process exited with exit status: 0"#
        );
        // Without string `action` names, fall back to compact JSON of `denied_actions`.
        let fallback = r#"{"event":"result","result":{"status":"SUCCESS","response":"","denied_actions":[{"reason":"blocked"}]}}"#;
        assert_eq!(
            agy_run_denial(fallback).as_deref(),
            Some(r#"denied: [{"reason":"blocked"}]"#)
        );
        let Err(Failed::Denied(note)) = agy_answer(&output(0, fallback, "")) else {
            panic!("expected Denied");
        };
        assert!(
            note.starts_with(r#"denied actions: [{"reason":"blocked"}]; "#),
            "{note}"
        );
        assert_eq!(
            agy_run_denial(r#"{"event":"result","result":{"status":"SUCCESS"}}"#),
            None
        );
        assert_eq!(agy_run_denial("not json\n"), None);
        assert_eq!(agy_run_denial(""), None);
    }

    #[test]
    fn agy_s_prompt_is_one_json_line_whatever_it_holds() {
        let prompt = "two\nlines with \"quotes\" and 'these'";
        let stdin = Harness::Agy
            .one_off("m", None, prompt, Session::None, Access::Read)
            .stdin;
        let text = String::from_utf8(stdin).unwrap();
        assert_eq!(text.matches('\n').count(), 1);
        let line: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(line["event"], "user");
        assert_eq!(
            line["message"]["content"],
            format!("{READ_ONLY_LINE}\n\n{prompt}")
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
