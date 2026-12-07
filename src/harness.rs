//! What `board` knows of each agent harness it starts: the command's name,
//! the arguments of a call, how the prompt goes in and how the answer is
//! read out. One place per harness, so a new harness, or a new kind of
//! call (the worker run's start and continue), is added here and nowhere
//! else.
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
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::thread;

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

    /// The read-only one-off: `prompt` answered on `model`, at `effort`
    /// (`None`: the harness's default, no flag), by a run that may read
    /// files and run `git diff`, `git log`, `git show` and `git status`,
    /// and nothing that writes.
    pub(crate) fn one_off(self, model: &str, effort: Option<&str>, prompt: &str) -> Call {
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
            // The prompt on stdin, the answer alone on stdout as text.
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
                    "text",
                ] {
                    arg(word);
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
                for word in ["-s", "read-only", "--ephemeral", "-"] {
                    arg(word);
                }
            }
            // Brief 64, item 5: `agentMode` empty puts the run in Default
            // mode, where reads are granted and everything else asks, which
            // headless denies; the allow list adds the git reads. Settings
            // for this session only, never saved. The prompt goes in only
            // as a stream-json line, which needs stream-json out.
            // Read-only but for one gap: an allowed git command with `--output`
            // writes a file, and agy's rules match command words, so no
            // deny catches `--output` after another argument (brief 65's
            // trial). Accepted (owner, 2026-12-07: "one-offs can write
            // commits"); rejected: no git allow list, no agy one-offs.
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
                let allow: Vec<String> = GIT_READS
                    .iter()
                    .map(|command| format!("command({command})"))
                    .collect();
                let settings = json!({"agentMode": "", "permissions": {"allow": allow}});
                arg("--settings");
                arg(&settings.to_string());
            }
        }
        let stdin = match self {
            Harness::Claude | Harness::Codex => prompt.as_bytes().to_vec(),
            Harness::Agy => {
                let line = json!({
                    "event": "user",
                    "message": {"role": "user", "content": prompt},
                });
                format!("{line}\n").into_bytes()
            }
        };
        Call { args, stdin }
    }

    /// The answer of a finished one-off, or why there is none.
    ///
    /// An empty answer is a failure: agy ends a denied turn with an empty
    /// response and exit 0 (brief 64, item 4), and a caller that took it
    /// for an answer would report a review that never happened.
    fn answer(self, output: &Output) -> Result<String, Failed> {
        let answer = match self {
            Harness::Claude | Harness::Codex => {
                if !output.status.success() {
                    return Err(Failed::Exit(exited(output)));
                }
                String::from_utf8_lossy(&output.stdout).into_owned()
            }
            Harness::Agy => agy_answer(output)?,
        };
        let answer = answer.trim();
        if answer.is_empty() {
            return Err(Failed::Empty);
        }
        Ok(answer.to_owned())
    }

    /// Runs the one-off with `program` in `cwd`.
    pub(crate) fn ask(
        self,
        program: &Path,
        cwd: &Path,
        model: &str,
        effort: Option<&str>,
        prompt: &str,
    ) -> Result<String, Failed> {
        let call = self.one_off(model, effort, prompt);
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
            // Kept, not shown: the harness's own noise (a banner, a
            // transcript, a sign-in warning) is neither the answer nor
            // `board`'s message. Only a failure quotes its last line.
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
        self.answer(&output)
    }
}

/// The git commands a one-off may run: what a review or an exploration of
/// a change reads.
const GIT_READS: [&str; 4] = ["git diff", "git log", "git show", "git status"];

/// A call of a harness: its arguments, after the command, and its stdin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Call {
    pub(crate) args: Vec<String>,
    pub(crate) stdin: Vec<u8>,
}

/// Why a one-off gave no answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failed {
    /// The command did not start, or could not be waited on.
    Start(String),
    /// It ended with a failure: the status and its last words.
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
            Failed::Denied(actions) => write!(f, "denied {actions}, so no answer"),
        }
    }
}

/// agy's answer: `result.response` of the last line of its stream-json.
fn agy_answer(output: &Output) -> Result<String, Failed> {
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
        let actions: Vec<String> = denied
            .iter()
            .map(|action| action["action"].as_str().unwrap_or("?").to_owned())
            .collect();
        return Err(Failed::Denied(actions.join(", ")));
    }
    if !output.status.success() || result["status"] != "SUCCESS" {
        let error = result["error"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| exited(output));
        return Err(Failed::Exit(error));
    }
    Ok(result["response"].as_str().unwrap_or_default().to_owned())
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
        harness.one_off("m1", effort, "p").args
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
    fn agy_s_prompt_is_one_json_line_whatever_it_holds() {
        let prompt = "two\nlines with \"quotes\" and 'these'";
        let stdin = Harness::Agy.one_off("m", None, prompt).stdin;
        let text = String::from_utf8(stdin).unwrap();
        assert_eq!(text.matches('\n').count(), 1);
        let line: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(line["event"], "user");
        assert_eq!(line["message"]["content"], prompt);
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
