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

use std::collections::HashSet;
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

use crate::roster::OneOff;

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
            .and_then(env::var_os)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| env::home_dir().unwrap_or_default().join(default))
    }

    /// The one-off: `prompt` answered on `model`, at `effort`
    /// (`None`: the harness's default, no flag), with its harness-specific
    /// restrictions. Codex uses a read-only sandbox; agy gets a read-only
    /// instruction in the prompt as a net against parallel writes.
    fn one_off(self, one_off: OneOff, model: &str, effort: Option<&str>, prompt: &str) -> Call {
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
            // Direct calls take the text answer. Reviews also need the
            // tool events: a denied call can still yield a normal answer.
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
                for word in [
                    "--disallowedTools",
                    "Bash(*--output*)",
                    "--no-session-persistence",
                    "--output-format",
                ] {
                    arg(word);
                }
                match one_off {
                    OneOff::Agent => arg("text"),
                    OneOff::Review(_) => {
                        arg("stream-json");
                        arg("--verbose");
                    }
                }
            }
            // Brief 63, item 5: the sandbox refuses a write; `--ephemeral`
            // keeps no session file; `-` reads the prompt from stdin; the
            // last message alone on stdout.
            Harness::Codex => {
                for word in ["exec", "-m", model] {
                    arg(word);
                }
                if let Some(effort) = effort {
                    arg("-c");
                    arg(&format!("model_reasoning_effort={effort}"));
                }
                for word in [
                    "-s",
                    "read-only",
                    "--ephemeral",
                    "--skip-git-repo-check",
                    "-",
                ] {
                    arg(word);
                }
            }
            // Let agy select the headless mode after login. In 1.5.25,
            // explicit --mode auto checks eligibility too early. The
            // read-only prompt reduces unintended parallel writes.
            // Brief 102: Agy 1.5.25 denied the headless HEAD read until
            // given this file rule. File and shell writes to .git still
            // failed. Under Codex 0.174.0, TMPDIR did not move agentapi
            // out of the read-only home directory, so review can fall back.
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
                arg("--settings");
                arg(r#"{"permissions":{"allow":["read_file(.git/HEAD)"]}}"#);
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
    fn answer(self, output: &Output, one_off: OneOff) -> Result<Answer, Failed> {
        let answer = match self {
            Harness::Claude if matches!(one_off, OneOff::Review(_)) => claude_review(output)?,
            Harness::Claude | Harness::Codex => {
                if !output.status.success() {
                    return Err(Failed::Exit(exited(output)));
                }
                Answer {
                    text: String::from_utf8_lossy(&output.stdout).into_owned(),
                    note: None,
                }
            }
            Harness::Agy => {
                let answer = agy_answer(output)?;
                if matches!(one_off, OneOff::Review(_))
                    && let Some(mut why) = agy_review_start_failure(&output.stdout)
                {
                    if let Some(note) = answer.note {
                        why.push_str("; ");
                        why.push_str(&note);
                    }
                    return Err(Failed::Exit(why));
                }
                answer
            }
        };
        if answer.text.trim().is_empty() {
            return Err(Failed::Empty);
        }
        Ok(Answer {
            text: answer.text.trim().to_owned(),
            note: answer.note,
        })
    }

    /// Runs the one-off with `program` in `cwd`.
    pub(crate) fn ask(
        self,
        one_off: OneOff,
        program: &Path,
        cwd: &Path,
        model: &str,
        effort: Option<&str>,
        prompt: &str,
    ) -> Result<Answer, Failed> {
        let call = self.one_off(one_off, model, effort, prompt);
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
        self.answer(&output, one_off)
    }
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
    pub(crate) fn work(self, model: &str, effort: Option<&str>, work: Work<'_>) -> Vec<String> {
        let mut args: Vec<String> = Vec::new();
        let mut arg = |word: &str| args.push(word.to_owned());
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
            // The trial needed approval for the board-data lock even
            // with `--add-dir`, so the report uses that approval path.
            // HTTPS Git and nested reviewers need network access.
            // `--approve-for-me` is an exec option, before `resume`.
            Harness::Codex => {
                for word in [
                    "exec",
                    "--approve-for-me",
                    "-c",
                    "sandbox_workspace_write.network_access=true",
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
            // Agy 1.5.25 enters Auto after login without --mode auto,
            // which checks eligibility too early. In brief 89 Auto
            // denied an unsandboxed board report even with the saved
            // command(board) rule, so keep the brief 83 worker flags.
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
                for word in [
                    "--dangerously-skip-permissions",
                    "--settings",
                    r#"{"permissions":{"deny":["command(git push)"]}}"#,
                    "--output-format",
                    "stream-json",
                ] {
                    arg(word);
                }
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
    args: &[String],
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
/// reports a denied action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Answer {
    pub(crate) text: String,
    pub(crate) note: Option<String>,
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

fn claude_review(output: &Output) -> Result<Answer, Failed> {
    let mut lines = output
        .stdout
        .split(|&b| b == b'\n')
        .filter(|l| !l.is_empty());
    let result = lines
        .next_back()
        .and_then(|line| serde_json::from_slice::<Value>(line).ok())
        .filter(|event| event["type"] == "result")
        .ok_or_else(|| {
            Failed::Exit(if output.status.success() {
                "no result line in its output".to_owned()
            } else {
                exited(output)
            })
        })?;
    let text = result["result"].as_str().unwrap_or_default();
    if !output.status.success() || result["is_error"] != false || result["subtype"] != "success" {
        let mut why = format!("{}: ", output.status);
        append_one_line(
            &mut why,
            if text.is_empty() {
                result["subtype"].as_str().unwrap_or("Claude review failed")
            } else {
                text
            },
        );
        return Err(Failed::Exit(why));
    }
    // The final denial list records permission decisions. An executed
    // Bash call can also return is_error, for example Git exit 128.
    let denied = result["permission_denials"]
        .as_array()
        .is_some_and(|denials| !denials.is_empty());
    if denied && !claude_read_diff(lines) {
        return Err(Failed::Exit(
            "tool permission denied and no successful read of the pending diff".to_owned(),
        ));
    }
    Ok(Answer {
        text: text.to_owned(),
        note: denied
            .then(|| "tool permission denied; successful read of the pending diff".to_owned()),
    })
}

/// Pair the literal review command with what Claude actually received.
/// A successful status or historical diff can also follow a denied read.
/// Guessing the meaning of arbitrary shell commands would credit those.
fn claude_read_diff<'a>(lines: impl Iterator<Item = &'a [u8]>) -> bool {
    let mut calls = HashSet::new();
    let mut saved_patches = HashSet::new();
    for line in lines {
        let Ok(event) = serde_json::from_slice::<Value>(line) else {
            continue;
        };
        let Some(blocks) = event["message"]["content"].as_array() else {
            continue;
        };
        for block in blocks {
            match (event["type"].as_str(), block["type"].as_str()) {
                (Some("assistant"), Some("tool_use"))
                    if block["name"] == "Bash"
                        && block["input"]["command"].as_str().map(str::trim)
                            == Some("git diff HEAD")
                        && let Some(id) = block["id"].as_str() =>
                {
                    calls.insert(id.to_owned());
                }
                (Some("user"), Some("tool_result")) if block["is_error"] != true => {
                    let result = &event["tool_use_result"];
                    let file = &result["file"];
                    // A preview can be followed by a denial of the actual
                    // file. Read's structured result names the path it read.
                    if result["type"] == "text"
                        && file["filePath"]
                            .as_str()
                            .is_some_and(|path| saved_patches.contains(path))
                        && file["content"]
                            .as_str()
                            .is_some_and(|text| !text.is_empty())
                    {
                        return true;
                    }
                    if !block["tool_use_id"]
                        .as_str()
                        .is_some_and(|id| calls.contains(id))
                    {
                        continue;
                    }
                    if let Some(path) = result["persistedOutputPath"].as_str() {
                        if result["stdout"]
                            .as_str()
                            .is_some_and(|text| text.starts_with("diff --git "))
                        {
                            saved_patches.insert(path.to_owned());
                        }
                    } else if block["content"]
                        .as_str()
                        .is_some_and(|text| text.starts_with("diff --git "))
                    {
                        return true;
                    }
                }
                _ => {}
            }
        }
    }
    false
}

/// Agy marks even a failure to launch the shell DONE. Only decline the
/// review when its tool output identifies a failed start and no other
/// command ran. A named agent may answer entirely from stdin.
fn agy_review_start_failure(stdout: &[u8]) -> Option<String> {
    let mut failure = None;
    for line in stdout.split(|&byte| byte == b'\n') {
        let Ok(event) = serde_json::from_slice::<Value>(line) else {
            continue;
        };
        let step = &event["step_update"];
        if event["event"] != "step_update"
            || step["step_type"] != "tool"
            || step["tool_name"] != "run_command"
            || step["state"] != "DONE"
        {
            continue;
        }
        let output = step["tool_info"]["output"].as_str()?;
        let mut lines = output.lines();
        let mut status = lines.next()?;
        if status.starts_with("Duration: ") {
            status = lines.next()?;
        }
        // The tool puts the launch or exit status before the command's
        // own output. An ordinary nonzero exit still ran the command.
        let why = status.strip_prefix("Command failed to run: ")?;
        let mut detail = String::from("no command ran: ");
        append_one_line(&mut detail, why);
        failure = Some(detail);
    }
    failure
}

/// agy's answer: `result.response` of the last line of its stream-json.
fn agy_answer(output: &Output) -> Result<Answer, Failed> {
    let stdout = String::from_utf8_lossy(&output.stdout);
    let last = stdout.lines().rev().find(|line| !line.trim().is_empty());
    let result = last
        .and_then(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|line| line["event"] == "result")
        .map(|line| line["result"].clone());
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
        harness.one_off(OneOff::Agent, "m1", effort, "p").args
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
            run: "run-id",
            line: "continue",
        };
        assert_eq!(
            Harness::Codex.work("m", None, start),
            [&prefix[..], &["-m", "m", "--json", "build"]].concat(),
        );
        assert_eq!(
            Harness::Codex.work("m", None, resume),
            [
                &prefix[..],
                &["resume", "-m", "m", "--json", "run-id", "continue"],
            ]
            .concat(),
        );
    }

    #[test]
    fn agy_skips_permission_prompts_and_denies_direct_push_on_start_and_resume() {
        let suffix = [
            "--model",
            "m",
            "--effort",
            "low",
            "--dangerously-skip-permissions",
            "--settings",
            r#"{"permissions":{"deny":["command(git push)"]}}"#,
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
            Harness::Agy.work("m", Some("low"), start),
            [&["-p", "build"][..], &suffix].concat(),
        );
        assert_eq!(
            Harness::Agy.work("m", Some("low"), resume),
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

    #[test]
    fn agy_one_off_allows_reading_only_head_in_its_session_rule() {
        assert_eq!(
            Harness::Agy
                .one_off(OneOff::Agent, "m", None, "review")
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
        let stdin = Harness::Agy.one_off(OneOff::Agent, "m", None, prompt).stdin;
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
