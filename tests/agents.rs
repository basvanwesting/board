//! The roster and the one-offs through the binary: `board agents`, `board
//! agent`, `board review`, the roster in lint, and the roster synced between clones.
//!
//! The harnesses are fakes: scripts named `claude`, `codex` and `agy` in a
//! directory that is the whole `PATH`, which record their arguments, stdin
//! and working directory beside themselves and print what the real ones
//! print (briefs 63, 64 and 65). The `PATH` holds only these fakes and Git
//! for project lookup, so installed harnesses never answer.

mod common;

use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};
use std::{env, fs};

use common::{Machine, Ran, World};

/// Several lines, both kinds of quote, and a blank line: what a review
/// prompt holds.
const PROMPT: &str = "Review the diff below.\n\nIt's a \"small\" change:\n  `x` -> 'y'\n";

/// A harness's output on stdout and its exit code, behind its own noise
/// on stderr.
struct Fake<'a> {
    stdout: &'a str,
    code: i32,
}

const ANSWER: Fake = Fake {
    stdout: "Looks right.\n",
    code: 0,
};

const CLAUDE_REVIEW: Fake = Fake {
    stdout: r#"{"type":"result","subtype":"success","is_error":false,"result":"Looks right.","permission_denials":[]}"#,
    code: 0,
};

#[test]
fn one_offs_refuse_unwritable_harnesses_before_launch() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    let claude = a.home().join(".claude");
    let codex = a.home().join(".codex");
    let gemini = a.home().join(".gemini");
    world.unwritable_dir(&claude);
    world.unwritable_dir(&codex);
    world.unwritable_dir(&gemini);
    a.write(
        "agents.md",
        "claude-fast claude m - fast anthropic review,agent\n\
         codex-std codex m - standard openai review,agent\n\
         agy-deep agy m - deep google review,agent\n",
    );
    a.write(
        "proj/briefs/1-build.md",
        "id: 1\nstatus: started\nagent: claude-fast\n\n# Build\n",
    );
    fake(&bin, "claude", &CLAUDE_REVIEW);
    fake(&bin, "codex", &ANSWER);
    fake(&bin, "agy", &ANSWER);

    for (command, skipped) in [
        (&["agent", "--tier", "fast"][..], 3),
        (&["agent", "claude-fast"][..], 1),
        (&["review", "1"][..], 3),
    ] {
        let stderr = board(&a, &bin, &a.proj(), command, PROMPT).failed(5);
        assert!(stderr.contains(
            "request approval and run the same command again outside the sandbox before falling back"
        ));
        assert_eq!(stderr.matches("is not writable here").count(), skipped);
        assert!(stderr.contains(&format!(
            "note: claude-fast passed over: {} is not writable here",
            claude.display()
        )));
        assert_eq!(args(&bin, "claude"), None);
        assert_eq!(args(&bin, "codex"), None);
        assert_eq!(args(&bin, "agy"), None);
    }

    fs::remove_file(bin.join("codex")).unwrap();
    fs::remove_file(bin.join("agy")).unwrap();
    for command in [
        &["agent", "--tier", "fast"][..],
        &["agent", "claude-fast"][..],
        &["review", "1"][..],
    ] {
        let stderr = board(&a, &bin, &a.proj(), command, PROMPT).failed(5);
        assert_eq!(stderr.matches("is not writable here").count(), 1);
        assert_eq!(args(&bin, "claude"), None);
    }

    // Codex's first launch gets a writable parent while Claude stays blocked.
    fs::remove_file(&codex).unwrap();
    fake(&bin, "codex", &ANSWER);
    let command = ["agent", "--tier", "fast"];
    let ran = board(&a, &bin, &a.proj(), &command, PROMPT);
    assert!(ran.stderr.contains("note: claude-fast passed over"));
    assert!(ran.stderr.ends_with("board: answered by codex-std\n"));
    assert_eq!(ran.code, 0, "{ran:?}");
    assert_eq!(ran.stdout, ANSWER.stdout.as_bytes());
    assert_eq!(args(&bin, "claude"), None);
    assert!(args(&bin, "codex").is_some());
    assert!(!codex.exists());
    assert!(fs::read_dir(a.home()).unwrap().all(|entry| {
        !entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".board-write-")
    }));

    fake(
        &bin,
        "codex",
        &Fake {
            stdout: "",
            code: 1,
        },
    );
    let stderr = board(&a, &bin, &a.proj(), &command, PROMPT).failed(4);
    assert!(stderr.contains("note: codex-std failed"));
    assert!(stderr.contains("no agent answered"));
    assert_eq!(args(&bin, "claude"), None);
}

/// agy's stream-json: an init line, a step, and the result line the answer
/// is read from (brief 64, item 5).
fn agy_lines(result: &str) -> String {
    format!(
        "{{\"event\":\"init\",\"init\":{{\"conversation_id\":\"c1\",\"model\":\"m\"}}}}\n\
         {{\"event\":\"step_update\",\"step_update\":{{\"text_delta\":\"Looks\"}}}}\n\
         {{\"event\":\"result\",\"result\":{result}}}\n"
    )
}

fn agy_denial_lines(result: &str) -> String {
    format!(
        "{{\"event\":\"init\",\"init\":{{\"conversation_id\":\"c1\",\"model\":\"m\"}}}}\n\
         {{\"event\":\"step_update\",\"step_update\":{{\"state\":\"ACTIVE\",\"step_type\":\"tool\",\"tool_name\":\"run_command\",\"tool_info\":{{\"name\":\"run_command\",\"parameters\":{{\"CommandLine\":\"git diff\"}}}}}}}}\n\
         {{\"event\":\"step_update\",\"step_update\":{{\"state\":\"ACTIVE\",\"step_type\":\"tool\",\"tool_name\":\"write_file\",\"tool_info\":{{\"name\":\"write_file\",\"parameters\":{{\"Path\":\"/tmp/earlier-file\"}}}}}}}}\n\
         {{\"event\":\"step_update\",\"step_update\":{{\"state\":\"ACTIVE\",\"step_type\":\"tool\",\"tool_name\":\"write_file\",\"tool_info\":{{\"name\":\"write_file\",\"parameters\":{{\"Path\":\"/home/project/file\"}}}}}}}}\n\
         {{\"event\":\"result\",\"result\":{result}}}\n"
    )
}

fn agy_answer() -> String {
    agy_lines(
        r#"{"conversation_id":"c1","status":"SUCCESS","response":"Looks right.\n","num_turns":1}"#,
    )
}

fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// The directory of fake harnesses, the whole `PATH` of the runs below.
fn bin(world: &World) -> PathBuf {
    let bin = world.dir().join("bin");
    fs::create_dir_all(&bin).unwrap();
    let path = env::var_os("PATH").expect("PATH set");
    let git = env::split_paths(&path)
        .map(|dir| dir.join("git"))
        .find(|git| {
            fs::metadata(git)
                .is_ok_and(|info| info.is_file() && info.permissions().mode() & 0o111 != 0)
        })
        .expect("git installed");
    std::os::unix::fs::symlink(std::path::absolute(git).unwrap(), bin.join("git")).unwrap();
    bin
}

/// Installs a fake `name`. Absolute paths and builtins only: the `PATH` is
/// the fakes' directory.
fn fake(bin: &Path, name: &str, fake: &Fake) {
    let file = bin.join(name);
    fs::write(
        &file,
        format!(
            "#!/bin/sh\n\
             printf '%s\\0' \"$@\" > \"$0.args\"\n\
             /bin/cat > \"$0.stdin\"\n\
             pwd > \"$0.cwd\"\n\
             printf 'banner and transcript\\n' >&2\n\
             printf '%s' {}\n\
             exit {}\n",
            quoted(fake.stdout),
            fake.code
        ),
    )
    .unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
}

/// The arguments a fake was called with, or `None` when it was not.
fn args(bin: &Path, name: &str) -> Option<Vec<String>> {
    let bytes = fs::read(bin.join(format!("{name}.args"))).ok()?;
    let text = String::from_utf8(bytes).unwrap();
    Some(
        text.strip_suffix('\0')
            .unwrap()
            .split('\0')
            .map(str::to_owned)
            .collect(),
    )
}

fn stdin(bin: &Path, name: &str) -> String {
    fs::read_to_string(bin.join(format!("{name}.stdin"))).unwrap()
}

/// `board <args>` on `machine` in `cwd`, with only `bin` on the `PATH` and
/// `input` on stdin.
fn board(machine: &Machine, bin: &Path, cwd: &Path, args: &[&str], input: &str) -> Ran {
    let mut child = machine
        .command()
        .env("PATH", bin)
        .current_dir(cwd)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("run board");
    // A refused command may exit before it reads: its answer is judged
    // from its output, not from this write.
    let _ = child
        .stdin
        .take()
        .expect("piped")
        .write_all(input.as_bytes());
    let Output {
        status,
        stdout,
        stderr,
    } = child.wait_with_output().expect("wait for board");
    Ran {
        code: status.code().expect("an exit code"),
        stdout,
        stderr: String::from_utf8(stderr).unwrap(),
    }
}

fn ask(machine: &Machine, bin: &Path, args: &[&str]) -> Ran {
    let mut all = vec!["agent"];
    all.extend_from_slice(args);
    board(machine, bin, &machine.proj(), &all, PROMPT)
}

const ROSTER: &str = "\
# name harness model effort tier supplier
claude-fast claude haiku low fast anthropic work,review,agent
codex-fast codex gpt-6-luna low fast openai work,review,agent
agy-fast agy gemini-4-hydrogen low fast google work,review,agent
";

/// Per harness: the exact read-only call, the prompt whole on stdin, the
/// answer alone on stdout, run where `board agent` runs, and the agent
/// that answered named on stderr.
#[test]
fn each_harness_gets_its_read_only_call_and_the_prompt_whole() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    a.write("agents.md", ROSTER);
    fake(&bin, "claude", &ANSWER);
    fake(&bin, "codex", &ANSWER);
    fake(
        &bin,
        "agy",
        &Fake {
            stdout: &agy_answer(),
            code: 0,
        },
    );
    let git_reads = ["git diff", "git log", "git show", "git status"];
    let cases: [(&str, &str, Vec<String>, String); 3] = [
        (
            "claude-fast",
            "claude",
            [
                "-p",
                "--model",
                "haiku",
                "--effort",
                "low",
                "--restricted",
                "--tools",
                "Read,Grep,Glob,Bash",
                "--strict-mcp-config",
                "--permission-mode",
                "dontAsk",
                "--allowedTools",
            ]
            .into_iter()
            .map(str::to_owned)
            .chain(git_reads.map(|read| format!("Bash({read}:*)")))
            .chain(
                [
                    "--disallowedTools",
                    "Bash(*--output*)",
                    "--no-session-persistence",
                    "--output-format",
                    "text",
                ]
                .map(str::to_owned),
            )
            .collect(),
            PROMPT.to_owned(),
        ),
        (
            "codex-fast",
            "codex",
            [
                "exec",
                "-m",
                "gpt-6-luna",
                "-c",
                "model_reasoning_effort=low",
                "-s",
                "read-only",
                "--ephemeral",
                "--skip-git-repo-check",
                "-",
            ]
            .map(str::to_owned)
            .to_vec(),
            PROMPT.to_owned(),
        ),
        (
            "agy-fast",
            "agy",
            [
                "--input-format",
                "stream-json",
                "--output-format",
                "stream-json",
                "--model",
                "gemini-4-hydrogen",
                "--effort",
                "low",
                "--settings",
                r#"{"permissions":{"allow":["read_file(.git/HEAD)"]}}"#,
            ]
            .map(str::to_owned)
            .to_vec(),
            concat!(
                r#"{"event":"user","message":{"content":"This is a read-only one-off: change no files and make no commits, since a worker may be building in this checkout.\n\nReview the diff below.\n\nIt's a \"small\" change:\n  `x` -> 'y'\n","role":"user"}}"#,
                "\n"
            )
            .to_owned(),
        ),
    ];
    for (name, command, expected_args, expected_stdin) in cases {
        let ran = ask(&a, &bin, &[name]);
        assert_eq!(
            (ran.code, ran.stdout.as_slice(), ran.stderr.as_str()),
            (
                0,
                &b"Looks right.\n"[..],
                &*format!("board: answered by {name}\n")
            ),
            "{name}"
        );
        assert_eq!(args(&bin, command), Some(expected_args), "{name}");
        assert_eq!(stdin(&bin, command), expected_stdin, "{name}");
        assert_eq!(
            fs::read_to_string(bin.join(format!("{command}.cwd"))).unwrap(),
            format!("{}\n", a.proj().display()),
            "{name}"
        );
    }
}

#[test]
fn an_effort_of_the_harness_s_default_leaves_the_flag_out() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    a.write(
        "agents.md",
        "codex-x codex gpt-6-luna - fast openai work,review,agent\n",
    );
    fake(&bin, "codex", &ANSWER);
    ask(&a, &bin, &["codex-x"]);
    assert_eq!(
        args(&bin, "codex"),
        Some(
            [
                "exec",
                "-m",
                "gpt-6-luna",
                "-s",
                "read-only",
                "--ephemeral",
                "--skip-git-repo-check",
                "-"
            ]
            .map(str::to_owned)
            .to_vec()
        )
    );
}

/// The lowest tier that fits first, the supplier asked against last, and
/// each one passed over or failed named on stderr before the one that
/// answered.
#[test]
fn a_tier_tries_the_next_agent_and_names_each_failure() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    a.write(
        "agents.md",
        "\
claude-deep claude opus high deep anthropic work,review,agent
codex-std codex gpt-6 medium standard openai work,review,agent
agy-std agy gemini-4 medium deep google work,review,agent
claude-std claude sonnet - standard anthropic work,review,agent
claude-fast claude haiku - fast anthropic work,review,agent
",
    );
    // codex fails, agy is denied a write, claude answers: the excluded
    // supplier's agents come last, the standard one before the deep one.
    fake(
        &bin,
        "codex",
        &Fake {
            stdout: "",
            code: 1,
        },
    );
    fake(
        &bin,
        "agy",
        &Fake {
            stdout: &agy_lines(
                r#"{"status":"SUCCESS","response":"","denied_actions":[{"action":"write_file","display_name":"Edit"}]}"#,
            ),
            code: 0,
        },
    );
    fake(&bin, "claude", &ANSWER);
    let ran = ask(
        &a,
        &bin,
        &["--tier", "standard", "--not-supplier", "anthropic"],
    );
    assert_eq!(
        (ran.code, ran.stdout.as_slice(), ran.stderr.as_str()),
        (
            0,
            &b"Looks right.\n"[..],
            "board: note: codex-std failed: exit 1: banner and transcript\n\
             board: note: agy-std failed: denied actions: [{\"action\":\"write_file\",\"display_name\":\"Edit\"}]; agy result status: \"SUCCESS\"; process exited with exit status: 0; agy stderr: \"banner and transcript\\n\", so no answer\n\
             board: answered by claude-std, of anthropic: the supplier --not-supplier names, \
             as no other answered\n"
        )
    );
    assert_eq!(args(&bin, "claude").unwrap()[2], "sonnet");

    // Without --not-supplier, the lowest tier with an answer wins.
    let ran = ask(&a, &bin, &["--tier", "standard"]);
    assert_eq!(ran.code, 0, "{ran:?}");
    assert!(
        ran.stderr.ends_with("board: answered by claude-std\n"),
        "{}",
        ran.stderr
    );
}

#[test]
fn review_uses_the_builders_roster_tier_and_supplier() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    a.write(
        "agents.md",
        "\
agy-fast agy gemini - fast google work,agent
codex-std codex gpt - standard openai work,review,agent\nunqualified agy m - standard other agent
claude-std claude sonnet - standard google work,review,agent
codex-fast codex gpt-mini - fast openai work,review,agent
",
    );
    fake(
        &bin,
        "agy",
        &Fake {
            stdout: &agy_answer(),
            code: 0,
        },
    );
    fake(&bin, "codex", &ANSWER);
    fake(&bin, "claude", &CLAUDE_REVIEW);
    a.write(
        "proj/briefs/1-build.md",
        "id: 1\nstatus: started\nworker: fast\nplanner: claude-std\nagent: codex-std\n\n# Build\n",
    );
    let cwd = a.proj().join("subdir");
    fs::create_dir(&cwd).unwrap();
    let first = board(&a, &bin, &cwd, &["review", "1"], PROMPT);
    assert_eq!(
        (first.code, first.stdout.as_slice(), first.stderr.as_str()),
        (
            0,
            ANSWER.stdout.as_bytes(),
            "board: answered by claude-std\n"
        )
    );
    assert_eq!(args(&bin, "agy"), None);
    assert_eq!(args(&bin, "codex"), None);
    assert_eq!(stdin(&bin, "claude"), PROMPT);
    assert_eq!(
        fs::read_to_string(bin.join("claude.cwd")).unwrap(),
        format!("{}\n", cwd.display())
    );
    fs::remove_file(bin.join("claude.args")).unwrap();

    a.write(
        "proj/briefs/2-build.md",
        "id: 2\nstatus: reported\nworker: fast\nagent: agy-fast\n\n# Build\n",
    );
    let second = board(&a, &bin, &cwd, &["review", "2"], PROMPT);
    assert_eq!(
        (
            second.code,
            second.stdout.as_slice(),
            second.stderr.as_str()
        ),
        (
            0,
            ANSWER.stdout.as_bytes(),
            "board: answered by codex-fast\n"
        )
    );
    assert_eq!(args(&bin, "agy"), None);
    assert_eq!(args(&bin, "claude"), None);
    assert_eq!(stdin(&bin, "codex"), PROMPT);
    assert!(!a.data().join(".git/board.lock").exists());
}

#[test]
fn claude_review_pairs_a_diff_result_with_its_call_after_denial() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    a.write(
        "agents.md",
        ROSTER.replace("low fast openai", "low standard openai"),
    );
    a.write(
        "proj/briefs/1-build.md",
        "id: 1\nstatus: started\nagent: agy-fast\n\n# Build\n",
    );
    fake(&bin, "codex", &ANSWER);
    // Same answer throughout. Only the tool events distinguish these turns.
    let events: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/claude-review-events.json")).unwrap();
    let cases: &[(&[&str], bool, &str)] = &[
        (&[], true, "codex-fast"),
        (&["diff_call", "diff_result"], true, "claude-fast"),
        (&["diff_call", "preview_result"], true, "codex-fast"),
        (
            &["diff_call", "preview_result", "read_saved"],
            true,
            "claude-fast",
        ),
        (&["read_saved"], true, "codex-fast"),
        (&["status_call", "status_result"], true, "codex-fast"),
        (&["diff_call", "unborn_result"], true, "codex-fast"),
        (
            &["diff_call", "status_call", "status_result"],
            true,
            "codex-fast",
        ),
        (&["status_call", "diff_result"], true, "codex-fast"),
        (&["diff_call", "unborn_result"], false, "claude-fast"),
    ];
    for &(steps, denied, reviewer) in cases {
        let mut lines = Vec::new();
        let mut answer = events["answer"].clone();
        if denied {
            lines.extend(["denial_call", "denial_result"].map(|key| events[key].to_string()));
        } else {
            answer["permission_denials"] = serde_json::json!([]);
        }
        lines.extend(steps.iter().map(|key| events[key].to_string()));
        lines.push(answer.to_string());
        let stream = lines.join("\n");
        fake(
            &bin,
            "claude",
            &Fake {
                stdout: &stream,
                code: 0,
            },
        );
        let ran = board(&a, &bin, &a.proj(), &["review", "1"], PROMPT);
        assert_eq!(
            (ran.code, ran.stdout.as_slice()),
            (0, ANSWER.stdout.as_bytes())
        );
        let note = if reviewer == "codex-fast" {
            "board: note: claude-fast failed: tool permission denied and no successful read of the pending diff\n"
        } else if denied {
            "board: note: claude-fast: tool permission denied; successful read of the pending diff\n"
        } else {
            ""
        };
        assert_eq!(
            ran.stderr,
            format!("{note}board: answered by {reviewer}\n"),
            "{steps:?}"
        );
        assert!(args(&bin, "claude").unwrap().ends_with(&[
            "--output-format".into(),
            "stream-json".into(),
            "--verbose".into()
        ]));
        if steps.is_empty() {
            // Replay these exact bytes. Direct calls still request text and
            // return their stdout verbatim, even when it happens to be JSON.
            let direct = ask(&a, &bin, &["claude-fast"]);
            assert_eq!(direct.code, 0);
            assert_eq!(direct.stderr, "board: answered by claude-fast\n");
            assert_eq!(direct.stdout, format!("{stream}\n").as_bytes());
        }
    }
    fake(
        &bin,
        "claude",
        &Fake {
            stdout: r#"{"type":"result","subtype":"error_max_turns","is_error":true}"#,
            code: 0,
        },
    );
    let failed = board(&a, &bin, &a.proj(), &["review", "1"], PROMPT);
    assert!(
        failed
            .stderr
            .contains("error_max_turns\nboard: answered by codex-fast\n")
    );
}

#[test]
fn agy_command_start_failures_only_disqualify_reviews_where_no_command_ran() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    a.write(
        "agents.md",
        "codex-fast codex m - fast openai work,review,agent\nagy-fast agy m - fast google work,review,agent\nclaude-fast claude m - standard anthropic work,review,agent\n",
    );
    a.write(
        "proj/briefs/1-build.md",
        "id: 1\nstatus: started\nagent: codex-fast\n\n# Build\n",
    );
    fake(&bin, "claude", &CLAUDE_REVIEW);

    // Terminal tool and result events from the trial, with neutral paths and marker.
    let events: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/agy-review-events.json")).unwrap();
    let review = ["review", "1"];
    let agent = ["agent", "agy-fast"];
    let cases: &[(_, &[&str], _, _)] = &[
        (review, &["failed_start"], "failure_response", true),
        (review, &["failed_start"], "plain_response", true),
        (
            review,
            &["failed_start", "exit_zero"],
            "plain_response",
            false,
        ),
        (review, &["exit_one"], "plain_response", false),
        (
            review,
            &["exit_one", "failed_start"],
            "plain_response",
            false,
        ),
        (review, &[], "plain_response", false),
        (agent, &["failed_start"], "failure_response", false),
    ];
    for &(command, steps, result, fallback) in cases {
        let output = steps
            .iter()
            .copied()
            .chain([result])
            .map(|key| events[key].to_string())
            .collect::<Vec<_>>()
            .join("\n");
        fake(
            &bin,
            "agy",
            &Fake {
                stdout: &output,
                code: 0,
            },
        );
        let ran = board(&a, &bin, &a.proj(), &command, PROMPT);
        let (stderr, answer) = if fallback {
            (
                "board: note: agy-fast failed: no command ran: failed to build host shell injection: failed to write agentapi script: open /home/user/.gemini/antigravity-cli/bin/agentapi: read-only file system.\nboard: answered by claude-fast\n",
                ANSWER.stdout,
            )
        } else {
            (
                "board: answered by agy-fast\n",
                events[result]["result"]["response"].as_str().unwrap(),
            )
        };
        assert_eq!(ran.stderr, stderr, "{command:?} {steps:?} {result}");
        assert_eq!((ran.code, ran.stdout.as_slice()), (0, answer.as_bytes()));
    }
}

#[test]
fn agy_review_keeps_the_denial_note_after_a_timed_launch_failure() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    a.write("agents.md", ROSTER);
    a.write(
        "proj/briefs/1-build.md",
        "id: 1\nstatus: started\nagent: claude-fast\n\n# Build\n",
    );
    let mut events: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/agy-review-events.json")).unwrap();
    let output = &mut events["failed_start"]["step_update"]["tool_info"]["output"];
    *output = format!("Duration: 2s\n{}", output.as_str().unwrap()).into();
    events["failure_response"]["result"]["denied_actions"] =
        serde_json::json!([{"action":"read_file"}]);
    let stream = format!("{}\n{}", events["failed_start"], events["failure_response"]);
    fake(
        &bin,
        "agy",
        &Fake {
            stdout: &stream,
            code: 0,
        },
    );
    fake(&bin, "claude", &CLAUDE_REVIEW);
    let ran = board(&a, &bin, &a.proj(), &["review", "1"], PROMPT);
    assert_eq!(ran.code, 0);
    let note = ran
        .stderr
        .lines()
        .find(|line| line.starts_with("board: note: agy-fast failed: no command ran:"))
        .unwrap();
    assert!(
        note.contains("read-only file system.; denied actions: [{\"action\":\"read_file\"}]"),
        "{note}"
    );
    assert!(ran.stderr.contains("board: answered by claude-fast"));
}

#[test]
fn review_names_a_same_supplier_fallback_and_fails_if_nobody_answers() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    a.write(
        "agents.md",
        "claude-fast claude haiku - fast anthropic work,review,agent\ncodex-fast codex gpt - fast openai work,review,agent\n",
    );
    a.write(
        "proj/briefs/1-build.md",
        "id: 1\nstatus: started\nagent: codex-fast\n\n# Build\n",
    );
    let failure = Fake {
        stdout: "",
        code: 1,
    };
    fake(&bin, "claude", &failure);
    fake(&bin, "codex", &ANSWER);
    let review = || board(&a, &bin, &a.proj(), &["review", "1"], PROMPT);
    let ran = review();
    assert_eq!(
        (ran.code, ran.stdout.as_slice(), ran.stderr.as_str()),
        (
            0,
            ANSWER.stdout.as_bytes(),
            "board: note: claude-fast failed: exit 1: banner and transcript\n\
          board: answered by codex-fast, of openai: review by the builder's own supplier, \
          a fallback to report as no other answered\n"
        )
    );
    fake(&bin, "codex", &failure);
    assert_eq!(
        review().failed(4),
        "board: note: claude-fast failed: exit 1: banner and transcript\n\
         board: note: codex-fast failed: exit 1: banner and transcript\n\
         board: review 1: no agent answered (claude-fast: failed; codex-fast: failed)\n"
    );
}

#[test]
fn review_refuses_a_brief_without_a_builder_in_the_roster() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    a.write("agents.md", ROSTER);
    fake(&bin, "codex", &ANSWER);
    a.write(
        "proj/briefs/1-build.md",
        "id: 1\nstatus: started\n\n# Build\n",
    );
    a.write(
        "proj/briefs/2-build.md",
        "id: 2\nstatus: started\nagent: gone\n\n# Build\n",
    );
    let review = |id| board(&a, &bin, &a.proj(), &["review", id], PROMPT);
    assert_eq!(
        review("1").failed(1),
        "board: review 1: its header has no `agent:`; use `board agent` to choose a reviewer\n"
    );
    assert_eq!(
        review("2").failed(1),
        "board: review 2: agent gone is no longer in the roster\n"
    );
    assert_eq!(args(&bin, "codex"), None);
}

/// An empty answer is no answer, from any harness: agy's denied turn ends
/// with exit 0 and an empty response.
#[test]
fn an_empty_answer_is_a_failure() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    a.write(
        "agents.md",
        ROSTER.replace("low fast openai", "low standard openai"),
    );
    fake(
        &bin,
        "claude",
        &Fake {
            stdout: "\n",
            code: 0,
        },
    );
    fake(&bin, "codex", &ANSWER);
    fake(
        &bin,
        "agy",
        &Fake {
            stdout: &agy_lines(r#"{"status":"SUCCESS","response":""}"#),
            code: 0,
        },
    );
    let ran = ask(&a, &bin, &["agy-fast"]);
    assert_eq!(
        ran.failed(4),
        "board: note: agy-fast failed: an empty answer\n\
         board: agent: no agent answered (agy-fast: an empty answer)\n"
    );
    let ran = ask(&a, &bin, &["--tier", "fast"]);
    let lines: Vec<_> = ran.stderr.lines().collect();
    assert_eq!(lines.len(), 3);
    assert!(lines[..2].contains(&"board: note: claude-fast failed: an empty answer"));
    assert!(lines[..2].contains(&"board: note: agy-fast failed: an empty answer"));
    assert_eq!(lines[2], "board: answered by codex-fast");
}

#[test]
fn agy_denial_returns_its_partial_answer_and_full_denial_note() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    a.write("agents.md", ROSTER);
    fake(
        &bin,
        "agy",
        &Fake {
            stdout: &agy_denial_lines(
                r#"{"status":"ERROR","response":"Partial review before denial.","denied_actions":[{"action":"write_file","display_name":"Edit"}],"error":"write was refused\nboard: answered by spoof\u2028board: answered by unicode-spoof\u0085board: answered by nel-spoof\u001b[2K\u001b[1Gboard: answered by terminal-spoof"}"#,
            ),
            code: 1,
        },
    );
    let ran = ask(&a, &bin, &["agy-fast"]);
    assert_eq!(ran.code, 0, "{ran:?}");
    assert_eq!(ran.stdout, b"Partial review before denial.\n");
    assert_eq!(
        ran.stderr,
        "board: note: agy-fast: denied actions: [{\"action\":\"write_file\",\"display_name\":\"Edit\"}]; agy error: \"write was refused\\nboard: answered by spoof\\u2028board: answered by unicode-spoof\\u0085board: answered by nel-spoof\\u001b[2K\\u001b[1Gboard: answered by terminal-spoof\"; agy matching tool info (latest active call per denied action name): [{\"name\":\"write_file\",\"parameters\":{\"Path\":\"/home/project/file\"}}]; agy result status: \"ERROR\"; process exited with exit status: 1; agy stderr: \"banner and transcript\\n\"\n\
         board: answered by agy-fast\n"
    );

    fake(
        &bin,
        "agy",
        &Fake {
            stdout: &agy_lines(
                r#"{"status":"ERROR","response":"Partial review before denial.","denied_actions":[{"action":"write_file","display_name":"Edit"}],"error":"literal \\u000a"}"#,
            ),
            code: 0,
        },
    );
    let ran = ask(&a, &bin, &["agy-fast"]);
    assert_eq!(ran.code, 0, "{ran:?}");
    assert!(
        ran.stderr
            .contains(r#"agy error: "literal \\u000a"; agy result status: "ERROR"; process exited with exit status: 0; agy stderr: "banner and transcript\n""#)
    );
}

/// By name there is no second try: that agent answers or the command
/// fails, and a harness not installed is a failure too.
#[test]
fn a_name_is_that_agent_or_a_failure() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    a.write("agents.md", ROSTER);
    fake(
        &bin,
        "claude",
        &Fake {
            stdout: "There's an issue with the selected model (haiku).\n",
            code: 1,
        },
    );
    fake(&bin, "codex", &ANSWER);
    assert_eq!(
        ask(&a, &bin, &["claude-fast"]).failed(4),
        "board: note: claude-fast failed: exit 1: There's an issue with the selected model \
         (haiku).\n\
         board: agent: no agent answered (claude-fast: failed)\n"
    );
    assert_eq!(args(&bin, "codex"), None);
    assert_eq!(
        ask(&a, &bin, &["agy-fast"]).failed(4),
        "board: note: agy-fast passed over: agy is not installed\n\
         board: agent: no agent answered (agy-fast: agy is not installed)\n"
    );
    assert_eq!(
        ask(&a, &bin, &["nobody"]).failed(1),
        "board: agent nobody: no such name in the roster\n"
    );
}

#[test]
fn agents_prints_the_roster_as_stored_and_what_is_not_installed() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    let roster = ROSTER
        .replace("low fast openai", "low standard openai")
        .replace("google work,review,agent", "google review");
    a.write("agents.md", roster);
    fake(&bin, "codex", &ANSWER);
    let listed = "claude-fast claude haiku low fast anthropic work,review,agent  (not installed)\n\
                  codex-fast codex gpt-6-luna low standard openai work,review,agent\n\
                  agy-fast agy gemini-4-hydrogen low fast google review  (not installed)\n";
    // In a project, at the clone's root, and outside every checkout.
    for cwd in [a.proj(), a.data(), a.home()] {
        assert_eq!(board(&a, &bin, &cwd, &["agents"], "").ok(), listed);
    }
    // Not installed: passed over, the next one asked.
    let ran = board(&a, &bin, &a.home(), &["agent", "--tier", "fast"], PROMPT);
    assert_eq!(
        (ran.code, ran.stderr.as_str()),
        (
            0,
            "board: note: claude-fast passed over: claude is not installed\n\
             board: answered by codex-fast\n"
        )
    );
}

/// A roster line that does not parse is a lint finding in every project,
/// and a command that needs the roster is refused, naming the file; a
/// missing roster is refused too, and no finding.
#[test]
fn a_roster_that_does_not_parse_is_refused_and_in_lint() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    fake(&bin, "codex", &ANSWER);
    a.write(
        "proj/briefs/1-build.md",
        "id: 1\nstatus: started\nagent: codex-fast\n\n# Build\n",
    );
    let review = || board(&a, &bin, &a.proj(), &["review", "1"], PROMPT);
    let file = a.data().join("agents.md");
    let missing = format!(
        "board: no roster at {}: one agent per line, \
         <name> <harness> <model> <effort> <tier> <supplier> <roles>\n",
        file.display()
    );
    assert_eq!(
        board(&a, &bin, &a.proj(), &["agents"], "").failed(1),
        missing
    );
    assert_eq!(ask(&a, &bin, &["codex-fast"]).failed(1), missing);
    assert_eq!(review().failed(1), missing);
    assert_eq!(a.board(&["lint"]).ok(), "ok\n");

    a.write(
        "agents.md",
        "codex-fast codex gpt-6-luna low fast openai work,review,agent\ncodex-fast codex m - fast openai work,review,agent\n\
         bad agy m - huge google work,review,agent\n",
    );
    let refused = format!(
        "board: {}:2: name `codex-fast` is line 1's too; names are unique; \
         fix the roster by hand\n",
        file.display()
    );
    assert_eq!(
        board(&a, &bin, &a.proj(), &["agents"], "").failed(1),
        refused
    );
    assert_eq!(ask(&a, &bin, &["codex-fast"]).failed(1), refused);
    assert_eq!(review().failed(1), refused);
    assert_eq!(args(&bin, "codex"), None);
    let findings = "agents.md:2: name `codex-fast` is line 1's too; names are unique; \
                    commands that need the roster are refused until it is fixed\n\
                    agents.md:3: tier `huge` is not fast, standard or deep; \
                    commands that need the roster are refused until it is fixed\n";
    assert_eq!(a.board(&["lint"]).out(1), findings);
    // Every project's lint, as the roster is every project's.
    assert_eq!(a.board(&["--board", "other", "lint"]).out(1), findings);
}

#[test]
fn malformed_roles_refuse_every_selection_and_are_reported_by_lint() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    fake(&bin, "codex", &ANSWER);
    a.write(
        "proj/briefs/1-build.md",
        "id: 1\nstatus: started\nagent: codex-fast\n\n# Build\n",
    );
    for (roles, diagnostic) in [
        ("", "6 words where an agent has seven"),
        (" check", "role `check` is not work, review or agent"),
        (" work,,review", "role `` is not work, review or agent"),
        (" work,work", "role `work` is repeated"),
    ] {
        a.write(
            "agents.md",
            format!("codex-fast codex m - fast openai{roles}\n"),
        );
        assert!(a.board(&["lint"]).out(1).contains(diagnostic));
        for args in [&["agent", "--tier", "fast"][..], &["review", "1"], &["run"]] {
            assert!(
                board(&a, &bin, &a.proj(), args, PROMPT)
                    .failed(1)
                    .contains(diagnostic)
            );
        }
        assert_eq!(args(&bin, "codex"), None);
    }
}

#[test]
fn an_explicit_name_can_ask_an_entry_without_the_agent_role() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    fake(&bin, "codex", &ANSWER);
    a.write("agents.md", "codex-fast codex m - fast openai review\n");
    assert!(
        ask(&a, &bin, &["--tier", "fast"])
            .failed(1)
            .contains("no eligible agent")
    );
    assert_eq!(args(&bin, "codex"), None);
    assert_eq!(
        ask(&a, &bin, &["codex-fast"]).stderr,
        "board: answered by codex-fast\n"
    );
}

#[test]
fn review_skips_entries_without_the_review_role_even_as_fallback() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    fake(&bin, "codex", &ANSWER);
    fake(&bin, "claude", &CLAUDE_REVIEW);
    a.write(
        "agents.md",
        "builder codex m - fast openai work\nother claude m - fast anthropic agent\n",
    );
    a.write(
        "proj/briefs/1-build.md",
        "id: 1\nstatus: started\nagent: builder\n\n# Build\n",
    );
    let ran = board(&a, &bin, &a.proj(), &["review", "1"], PROMPT);
    assert!(ran.failed(1).contains("no eligible agent"));
    assert_eq!(args(&bin, "claude"), None);
    assert_eq!(args(&bin, "codex"), None);
}

#[test]
fn an_empty_prompt_is_refused_before_any_harness_runs() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    a.write("agents.md", ROSTER);
    fake(&bin, "codex", &ANSWER);
    let ran = board(&a, &bin, &a.proj(), &["agent", "codex-fast"], " \n");
    assert_eq!(
        ran.failed(2),
        "board: agent: no text on stdin, which is where it is read from\n"
    );
    assert_eq!(args(&bin, "codex"), None);
    assert_eq!(
        board(
            &a,
            &bin,
            &a.proj(),
            &["agent", "--not-supplier", "x"],
            PROMPT
        )
        .code,
        2
    );
}

/// The roster is a board file: a hand edit goes out with the next write,
/// and one changed on two clones keeps the remote's, the clone's saved
/// beside it as `.local` and reported by lint until it is deleted.
#[test]
fn a_roster_edited_on_two_clones_keeps_the_remote_s_and_saves_the_local_one() {
    let world = World::new();
    let (a, b) = (world.a(), world.b());
    a.write("agents.md", ROSTER);
    a.board(&["sync"]).ok();
    b.board(&["sync"]).ok();
    assert_eq!(
        world.remote_file("agents.md").as_deref(),
        Some(ROSTER.as_bytes())
    );
    let from_b = format!("{ROSTER}codex-deep codex gpt-6 high deep openai work,review,agent\n");
    let from_a = format!("{ROSTER}claude-deep claude opus high deep anthropic work,review,agent\n");
    b.write("agents.md", &from_b);
    b.board(&["sync"]).ok();
    a.write("agents.md", &from_a);
    let copy = a.data().join("agents.md.local");
    let finding = "board: lint: agents.md.local: unmerged local version of the roster; \
                   merge it by hand, then delete this file\n";
    let ran = a.board(&["sync"]);
    assert_eq!(
        (ran.code, ran.stderr),
        (
            0,
            format!(
                "board: merged 1 local commit\n\
                 board: conflict: the roster changed here and on the remote; the remote \
                 version is kept, yours is saved as {}\n{finding}",
                copy.display()
            )
        )
    );
    for kept in [world.remote_file("agents.md"), a.file("agents.md")] {
        assert_eq!(kept.as_deref(), Some(from_b.as_bytes()));
    }
    assert_eq!(fs::read_to_string(&copy).unwrap(), from_a);
    assert_eq!(a.board(&["lint"]).out(1), &finding["board: lint: ".len()..]);
    fs::remove_file(&copy).unwrap();
    assert_eq!(a.board(&["lint"]).ok(), "ok\n");
}
