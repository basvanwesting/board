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
use std::time::Duration;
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

/// [`ANSWER`] as claude gives it: one `--output-format json` result line
/// (Claude Code 2.1.340, brief 133).
const CLAUDE_ANSWER: Fake = Fake {
    stdout: concat!(
        r#"{"type":"result","subtype":"success","is_error":false,"#,
        r#""result":"Looks right.\n","permission_denials":[]}"#,
        "\n"
    ),
    code: 0,
};

fn reviews(a: &Machine) -> PathBuf {
    a.home().join(".local/state/board/reviews/proj")
}

#[test]
fn one_offs_refuse_unwritable_harnesses_before_launch() {
    let world = World::new();
    let a = world.a();
    fs::write(a.proj().join("pending"), "patch content\n").unwrap();
    let bin = bin(&world);
    let claude = a.home().join(".claude");
    let codex = a.home().join(".codex");
    let gemini = a.home().join(".gemini");
    world.unwritable_dir(&claude);
    world.unwritable_dir(&codex);
    world.unwritable_dir(&gemini);
    // A harness-state refusal defers cleanup until the retry.
    let stale = reviews(&a).join("patch-8-18930db5-9d74-4fa2-a7f0-81d14591ab32");
    fs::create_dir_all(&stale).unwrap();
    a.write(
        "agents.md",
        "claude-fast claude m - fast anthropic review,agent\n\
         codex-std codex m - standard openai review,agent\n\
         agy-deep agy m - deep google review,agent\n",
    );
    a.write(
        "proj/briefs/1-build.md",
        "id: 1\nstatus: started\nagent: claude-fast\n\n# Build\n\n## Task\nBuild it.\n",
    );
    fake(&bin, "claude", &CLAUDE_ANSWER);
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
    assert!(stale.is_dir());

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
    executable(
        &file,
        &format!(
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
    );
}

fn executable(file: &Path, script: &str) {
    fs::write(file, script).unwrap();
    fs::set_permissions(file, fs::Permissions::from_mode(0o755)).unwrap();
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
    run_board(&mut board_command(machine, bin, cwd, args), input)
}

fn board_command(
    machine: &Machine,
    bin: &Path,
    cwd: &Path,
    args: &[&str],
) -> std::process::Command {
    let mut command = machine.command();
    command
        .env("PATH", bin)
        .current_dir(cwd)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

fn run_board(command: &mut std::process::Command, input: &str) -> Ran {
    let mut child = command.spawn().expect("run board");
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

/// What a build review says of a brief without `run:`, as these fixtures
/// are: it keeps no reviewer session, so each call is the plain one-off
/// (`a_build_review_without_a_run_id_keeps_no_session` in `tests/review.rs`).
const NO_RUN: &str =
    "board: note: review 1: its header has no `run:`, so no review session is kept\n";

fn review_fixture(a: &Machine, builder: &str) {
    a.write(
        "proj/briefs/1-build.md",
        format!("id: 1\nstatus: started\nagent: {builder}\n\n# Build\n\n## Task\nBuild it.\n"),
    );
    fs::write(a.proj().join("pending"), "patch content\n").unwrap();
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
    fake(&bin, "claude", &CLAUDE_ANSWER);
    fake(&bin, "codex", &ANSWER);
    fake(
        &bin,
        "agy",
        &Fake {
            stdout: &agy_answer(),
            code: 0,
        },
    );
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
            .chain(
                [
                    "Bash(git diff:*)",
                    "Bash(git log:*)",
                    "Bash(git show:*)",
                    "Bash(git status:*)",
                    "Bash(board show:*)",
                    "Bash(board ls:*)",
                    "Bash(board agents:*)",
                    "--disallowedTools",
                    "Bash(*--output*)",
                    "--add-dir",
                    "/",
                    "--no-session-persistence",
                    "--output-format",
                    "json",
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
            vec![
                "--input-format".to_owned(),
                "stream-json".to_owned(),
                "--output-format".to_owned(),
                "stream-json".to_owned(),
                "--model".to_owned(),
                "gemini-4-hydrogen".to_owned(),
                "--effort".to_owned(),
                "low".to_owned(),
                "--settings".to_owned(),
                r#"{"permissions":{"allow":["read_file(/)"]}}"#.to_owned(),
            ],
            concat!(
                r#"{"event":"user","message":{"content":"This is a read-only one-off: change no files and make no commits, since a worker may be building in this checkout.\n\nReview the diff below.\n\nIt's a \"small\" change:\n  `x` -> 'y'\n","role":"user"}}"#,
                "\n"
            )
            .to_owned(),
        ),
    ];
    for (name, command, expected_args, expected_stdin) in cases {
        // A named one-off also works outside a Git checkout.
        let ran = board(&a, &bin, &a.home(), &["agent", name], PROMPT);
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
            format!("{}\n", a.home().display()),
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
    fake(&bin, "claude", &CLAUDE_ANSWER);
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
             board: answered by claude-std\n\
             board: note: anthropic is the supplier named by --not-supplier. No other supplier answered.\n"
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
    fs::write(a.proj().join("pending"), "patch content\n").unwrap();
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
    fake(&bin, "claude", &CLAUDE_ANSWER);
    a.write(
        "proj/briefs/1-build.md",
        "id: 1\nstatus: started\nworker: fast\nplanner: claude-std\nagent: codex-std\n\n# Build\n\n## Task\nBuild it.\n",
    );
    let cwd = a.proj().join("subdir");
    fs::create_dir(&cwd).unwrap();
    let first = board(&a, &bin, &cwd, &["review", "1"], PROMPT);
    assert_eq!(
        (first.code, first.stdout.as_slice(), first.stderr.as_str()),
        (
            0,
            ANSWER.stdout.as_bytes(),
            format!("{NO_RUN}board: answered by claude-std\n").as_str()
        )
    );
    assert_eq!(args(&bin, "agy"), None);
    assert_eq!(args(&bin, "codex"), None);
    assert!(stdin(&bin, "claude").contains("Build it."));
    assert_eq!(
        fs::read_to_string(bin.join("claude.cwd")).unwrap(),
        format!("{}\n", a.proj().display())
    );
    fs::remove_file(bin.join("claude.args")).unwrap();

    a.write(
        "proj/briefs/2-build.md",
        "id: 2\nstatus: reported\nworker: fast\nagent: agy-fast\n\n# Build\n\n## Task\nBuild it.\n",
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
            format!(
                "{}board: answered by codex-fast\n",
                NO_RUN.replace("review 1", "review 2")
            )
            .as_str()
        )
    );
    assert_eq!(args(&bin, "agy"), None);
    assert_eq!(args(&bin, "claude"), None);
    assert_eq!(
        stdin(&bin, "codex"),
        stdin(&bin, "claude")
            .replace("brief 1:", "brief 2:")
            .replace("`board show 1`", "`board show 2`")
    );
    assert!(!a.data().join(".git/board.lock").exists());
}

#[test]
fn review_frames_the_task_amendments_scope_limits_requested_note_and_pending_diff() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    let cwd = a.proj();
    a.write(
        "agents.md",
        "codex-fast codex m - fast openai work,review\n",
    );
    a.write(
        "proj/briefs/1-build.md",
        "id: 1\nstatus: started\nagent: codex-fast\n\n# Build\n\n## Task\n  task marker  \n\n\
         ## Design\nprivate design marker\n\n## Amendments\n  amendment marker  \n\n\
         ## Out of scope\n  scope marker  \n\n## Not doable by the worker\n  limit marker  \n\n\
         ## Worker protocol\nprivate protocol marker\n\n## Report\nprivate report marker\n",
    );
    fake(&bin, "codex", &ANSWER);
    fs::write(cwd.join("new"), "new file marker\n").unwrap();
    let preview = board(
        &a,
        &bin,
        &cwd,
        &["review", "1", "--prompt", "--note"],
        PROMPT,
    );
    assert_eq!(preview.code, 0, "{}", preview.stderr);
    assert_eq!(args(&bin, "codex"), None);
    let ran = board(&a, &bin, &cwd, &["review", "1", "--note"], PROMPT);
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    let prompt = stdin(&bin, "codex");
    assert_eq!(preview.stdout, prompt.as_bytes());
    assert_eq!(
        prompt.lines().next().unwrap(),
        "Project proj, brief 1: Build. `board show 1` prints the whole brief, including its Design."
    );
    assert!(!prompt.contains("Edit nothing and run nothing that writes."));
    let ordered = [
        "Judge the diff against the Task and any Amendments.",
        "Change no tracked file and commit nothing.",
        "Run the project's checks (tests, lint or build) when needed to resolve a doubt about the change.",
        "Avoid repeating the builder's checks routinely. Stop what you start.",
        "Read what helps you judge this change",
        "Report concrete failures or costs, no taste.",
        "check each claim against the diff.",
        "## Task\n  task marker  \n",
        "These later answers and decisions also apply to the build.",
        "## Amendments\n  amendment marker  \n",
        "A change left out for either of the following reasons is no finding.",
        "## Out of scope\n  scope marker  \n",
        "## Not doable by the worker\n  limit marker  \n",
        "Builder's note",
        PROMPT,
        "diff --git a/new b/new",
        "+new file marker\n",
    ];
    let mut remaining = prompt.as_str();
    for wanted in ordered {
        remaining = remaining
            .split_once(wanted)
            .unwrap_or_else(|| panic!("missing or out of order: {wanted:?} in {prompt}"))
            .1;
    }
    assert!(!prompt.contains("private "));
    assert_eq!(board(&a, &bin, &cwd, &["review", "1"], PROMPT).code, 0);
    assert!(!stdin(&bin, "codex").contains(PROMPT));
    assert!(
        board(&a, &bin, &cwd, &["review", "1", "--note"], " \n")
            .failed(2)
            .contains("no text on stdin")
    );

    review_fixture(&a, "codex-fast");
    assert_eq!(board(&a, &bin, &cwd, &["review", "1"], "").code, 0);
    let prompt = stdin(&bin, "codex");
    assert!(!prompt.contains("## Amendments"));
    assert!(!prompt.contains("## Out of scope"));
    assert!(!prompt.contains("## Not doable by the worker"));
    assert!(!prompt.contains("Builder's note"));

    let path = a.data().join("proj/briefs/1-build.md");
    let mut brief = fs::read_to_string(&path).unwrap();
    brief.push_str("\n## Out of scope\n\n## Not doable by the worker\n  \n");
    fs::write(path, brief.replace("# Build\n", "# \n")).unwrap();
    let empty = board(&a, &bin, &cwd, &["review", "1", "--prompt"], "");
    assert_eq!(empty.code, 0, "{}", empty.stderr);
    let empty = String::from_utf8(empty.stdout).unwrap();
    assert!(empty.starts_with("Project proj, brief 1: build."));
    assert!(!empty.contains("## Out of scope"));
    assert!(!empty.contains("## Not doable by the worker"));
    assert!(!empty.contains("A change left out"));
}

#[test]
fn review_without_note_answers_with_stdin_still_open() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    a.write(
        "agents.md",
        "codex-fast codex m - fast openai work,review\n",
    );
    review_fixture(&a, "codex-fast");
    fake(&bin, "codex", &ANSWER);
    let mut child = board_command(&a, &bin, &a.proj(), &["review", "1"])
        .spawn()
        .unwrap();
    let open = child.stdin.take().unwrap();
    let (send, receive) = std::sync::mpsc::channel();
    let waiter = std::thread::spawn(move || {
        send.send(child.wait_with_output()).unwrap();
    });
    let result = receive.recv_timeout(Duration::from_secs(3));
    drop(open);
    waiter.join().unwrap();
    let output = result.expect("review waited for EOF").unwrap();
    assert!(output.status.success());
    assert_eq!(output.stdout, ANSWER.stdout.as_bytes());
}

#[test]
fn review_collects_pending_changes_without_touching_the_index() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    let cwd = a.proj();
    let index = cwd.join(".git/index");
    a.write(
        "agents.md",
        "codex-fast codex m - fast openai work,review\n",
    );
    review_fixture(&a, "codex-fast");
    for path in ["staged", "unstaged", "restored"] {
        fs::write(cwd.join(path), "old\n").unwrap();
    }
    fs::write(cwd.join(".gitignore"), "ignored\n").unwrap();
    a.git(
        &cwd,
        ["add", ".gitignore", "staged", "unstaged", "restored"],
    );
    a.git(&cwd, ["commit", "-qm", "base"]);
    fs::write(cwd.join("staged"), "staged marker\n").unwrap();
    fs::write(cwd.join("restored"), "staged then reverted marker\n").unwrap();
    a.git(&cwd, ["add", "staged", "restored"]);
    fs::write(cwd.join("restored"), "old\n").unwrap();
    fs::write(cwd.join("unstaged"), "unstaged marker\n").unwrap();
    fs::write(cwd.join("-"), "dash marker\n").unwrap();
    fs::write(cwd.join("binary"), b"\0binary marker").unwrap();
    fs::write(cwd.join("ignored"), "ignored marker\n").unwrap();
    fake(&bin, "codex", &ANSWER);
    let status = || world.git_output(&cwd, ["status", "--porcelain"]).stdout;
    let before = status();
    let index_before = fs::read(&index).unwrap();
    let ran = board(&a, &bin, &cwd, &["review", "1"], "");
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    let prompt = stdin(&bin, "codex");
    for patch in [
        "+staged marker",
        "+staged then reverted marker",
        "-staged then reverted marker",
        "+unstaged marker",
        "+patch content",
        "+dash marker",
        "Binary files /dev/null and b/binary differ",
    ] {
        assert!(prompt.contains(patch), "missing {patch:?} in {prompt}");
    }
    assert!(!prompt.contains("ignored"));
    assert_eq!(fs::read(&index).unwrap(), index_before);
    assert_eq!(status(), before);
}

#[test]
fn review_refuses_an_empty_diff_without_starting_a_reviewer() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    review_fixture(&a, "codex-fast");
    a.write(
        "agents.md",
        "codex-fast codex m - fast openai work,review\n",
    );
    fs::remove_file(a.proj().join("pending")).unwrap();
    fake(&bin, "codex", &ANSWER);
    for command in [&["review", "1"][..], &["review", "1", "--prompt"]] {
        assert!(
            board(&a, &bin, &a.proj(), command, "")
                .failed(1)
                .contains("no pending diff against HEAD")
        );
    }
    assert_eq!(args(&bin, "codex"), None);
}

#[cfg(debug_assertions)]
#[test]
fn review_spills_checks_the_token_and_cleans_up_in_clones_and_worktrees() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    review_fixture(&a, "codex-fast");
    a.write("agents.md", "codex-fast codex m - fast openai work,review\nclaude-fast claude m - fast anthropic review\n");
    let clone = a.proj();
    let linked = world.dir().join("linked");
    a.git(
        &clone,
        [
            Path::new("worktree"),
            Path::new("add"),
            Path::new("-qb"),
            Path::new("linked"),
            &linked,
        ],
    );
    fs::copy(clone.join("pending"), linked.join("pending")).unwrap();
    let reviews = reviews(&a);
    let spills_gone = || {
        fs::read_dir(&reviews).unwrap().all(|entry| {
            !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with("patch-")
        })
    };
    for cwd in [&clone, &linked] {
        let stale = reviews.join("patch-9-18930db5-9d74-4fa2-a7f0-81d14591ab32");
        let run = |args| {
            run_board(
                board_command(&a, &bin, cwd, args).env("BOARD_TEST_REVIEW_INLINE_BYTES", "1"),
                "",
            )
        };
        fs::create_dir_all(&stale).unwrap();
        fs::write(stale.join("patch.diff"), "stale diff").unwrap();
        let preview = run(&["review", "1", "--prompt"]);
        assert_eq!(preview.code, 0, "{}", preview.stderr);
        assert!(String::from_utf8_lossy(&preview.stdout).contains("+patch content"));
        assert!(stale.exists());
        assert_eq!(args(&bin, "codex"), None);

        // The clone's reviewer runs a second review before reading its own
        // token. The linked reviewer inherits a known permissive umask.
        // Both must still find their own token in a private patch file.
        executable(
            &bin.join("claude"),
            &format!(
                r#"#!/bin/sh
set -eu
patch=$(/bin/sed -n 's/^Read the entire diff file at \(.*\) before judging\..*/\1/p')
dir=${{patch%/*}}
[ "${{dir%/*}}" = {reviews} ]
set -- "$dir"/*
[ "$#" -eq 1 ] && [ "$1" = "$patch" ] || exit 91
[ -n "$(/usr/bin/find "$1" -perm 0600 -type f)" ] || exit 92
if [ "$PWD" = {clone} ]; then
    (cd {linked} && umask 000 && {board} review 1 >/dev/null)
fi
/bin/grep -Fq '+patch content' "$1"
token=$(/bin/tail -n 1 "$1")
printf '{{"type":"result","subtype":"success","is_error":false,"result":"%s\\nLooks right.\\n"}}\n' "$token"
"#,
                clone = quoted(clone.to_str().unwrap()),
                reviews = quoted(reviews.to_str().unwrap()),
                linked = quoted(linked.to_str().unwrap()),
                board = quoted(env!("CARGO_BIN_EXE_board")),
            ),
        );
        let ran = run(&["review", "1"]);
        assert_eq!(ran.code, 0, "{}", ran.stderr);
        assert_eq!(ran.stdout, ANSWER.stdout.as_bytes());
        assert!(ran.stderr.contains("answered by claude-fast"));
        assert!(spills_gone());

        fake(&bin, "claude", &CLAUDE_ANSWER);
        fake(&bin, "codex", &ANSWER);
        assert!(
            run(&["review", "1"])
                .failed(4)
                .contains("codex-fast failed: did not read the diff file")
        );
        assert!(spills_gone());

        a.write(
            "agents.md",
            "codex-fast codex m - fast openai work\nagy-fast agy m - fast google review\n",
        );
        let denied = agy_lines(
            r#"{"status":"SUCCESS","response":"Partial reply","denied_actions":[{"action":"read_file"}]}"#,
        );
        fake(
            &bin,
            "agy",
            &Fake {
                stdout: &denied,
                code: 0,
            },
        );
        let stderr = run(&["review", "1"]).failed(4);
        assert!(stderr.contains("agy-fast: denied actions: [{\"action\":\"read_file\"}]"));
        assert!(stderr.contains("agy-fast failed: did not read the diff file"));
        assert!(spills_gone());
        assert_eq!(
            args(&bin, "agy"),
            Some(vec![
                "--input-format".to_owned(),
                "stream-json".to_owned(),
                "--output-format".to_owned(),
                "stream-json".to_owned(),
                "--model".to_owned(),
                "m".to_owned(),
                "--add-dir".to_owned(),
                a.data().to_str().unwrap().to_owned(),
                "--settings".to_owned(),
                r#"{"permissions":{"allow":["command(board)","read_file(/)","write_file(/)"]}}"#
                    .to_owned(),
            ])
        );
        a.write("agents.md", "codex-fast codex m - fast openai work,review\nclaude-fast claude m - fast anthropic review\n");

        fs::create_dir(&stale).unwrap();
        fs::write(stale.join("patch.diff"), "stale diff").unwrap();
        fs::remove_file(cwd.join("pending")).unwrap();
        assert!(run(&["review", "1"]).failed(1).contains("no pending diff"));
        assert!(spills_gone());
        for name in ["claude", "codex"] {
            let _ = fs::remove_file(bin.join(format!("{name}.args")));
        }
    }
}

#[test]
fn inline_review_answers_with_an_unwritable_state_parent() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    review_fixture(&a, "codex-fast");
    a.write(
        "agents.md",
        "codex-fast codex m - fast openai work,review\n",
    );
    fake(&bin, "codex", &ANSWER);
    let state = world.dir().join("unwritable-state");
    world.unwritable_dir(&state);
    let ran = run_board(
        board_command(&a, &bin, &a.proj(), &["review", "1"]).env("XDG_STATE_HOME", &state),
        "",
    );
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    assert_eq!(ran.stdout, ANSWER.stdout.as_bytes());
    assert!(!state.join("board/reviews/proj").exists());

    // On a writable retry a killed review's patch can be reclaimed,
    // including when another file has since been put beside it.
    let abandoned = reviews(&a).join("patch-8-18930db5-9d74-4fa2-a7f0-81d14591ab32");
    fs::create_dir_all(&abandoned).unwrap();
    fs::write(abandoned.join("patch.diff"), "abandoned").unwrap();
    fs::write(abandoned.join("keep"), "someone else's file").unwrap();
    let retry = board(&a, &bin, &a.proj(), &["review", "1"], "");
    assert_eq!(retry.code, 0, "{}", retry.stderr);
    assert!(!abandoned.join("patch.diff").exists());
    assert!(abandoned.join("keep").exists());
}

/// A Claude turn that ended on denied calls is credited with its text and
/// a note naming them, as Agy's is; without text it is no answer, and
/// the next reviewer answers (brief 133).
#[test]
fn claude_review_with_denied_calls_returns_its_text_with_a_note() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    review_fixture(&a, "codex-fast");
    a.write(
        "agents.md",
        "claude-fast claude m - fast anthropic review\ncodex-fast codex m - fast openai work\n",
    );
    let denied = |text: &str| {
        format!(
            "{{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"{text}\",\"permission_denials\":[{{\"tool_name\":\"Bash\",\"tool_use_id\":\"t1\",\"tool_input\":{{\"command\":\"touch x.txt\"}}}}]}}\n"
        )
    };
    fake(
        &bin,
        "claude",
        &Fake {
            stdout: &denied("Looks right.\\n"),
            code: 0,
        },
    );
    let ran = board(&a, &bin, &a.proj(), &["review", "1"], "");
    assert_eq!(
        ran.stderr,
        format!(
            "{NO_RUN}board: note: claude-fast: denied calls: Bash(touch x.txt)\n\
             board: answered by claude-fast\n"
        )
    );
    assert_eq!(ran.stdout, ANSWER.stdout.as_bytes());
    fake(
        &bin,
        "claude",
        &Fake {
            stdout: &denied(""),
            code: 0,
        },
    );
    fake(
        &bin,
        "agy",
        &Fake {
            stdout: &agy_answer(),
            code: 0,
        },
    );
    a.write(
        "agents.md",
        "claude-fast claude m - fast anthropic review\nagy-std agy m - standard google review\ncodex-fast codex m - fast openai work\n",
    );
    let ran = board(&a, &bin, &a.proj(), &["review", "1"], "");
    assert_eq!(
        (ran.code, ran.stdout.as_slice(), ran.stderr.as_str()),
        (
            0,
            ANSWER.stdout.as_bytes(),
            format!(
                "{NO_RUN}board: note: claude-fast failed: denied calls: Bash(touch x.txt), so no \
                 answer\nboard: answered by agy-std\n"
            )
            .as_str()
        )
    );
}

/// An error result is no answer whatever the exit status: its text is an
/// error message (brief 133).
#[test]
fn a_claude_error_result_with_exit_0_fails_over_to_the_next_reviewer() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    review_fixture(&a, "codex-fast");
    a.write(
        "agents.md",
        "claude-fast claude m - fast anthropic review\nagy-std agy m - standard google review\ncodex-fast codex m - fast openai work\n",
    );
    fake(
        &bin,
        "agy",
        &Fake {
            stdout: &agy_answer(),
            code: 0,
        },
    );
    for (fields, why) in [
        (
            r#""subtype":"success","is_error":true,"result":"Prompt is too long""#,
            "exit 0: Prompt is too long",
        ),
        (
            r#""subtype":"error_max_turns","is_error":false,"result":"Half a review""#,
            "exit 0: error_max_turns: Half a review",
        ),
    ] {
        fake(
            &bin,
            "claude",
            &Fake {
                stdout: &format!("{{\"type\":\"result\",{fields}}}\n"),
                code: 0,
            },
        );
        let ran = board(&a, &bin, &a.proj(), &["review", "1"], "");
        assert_eq!(
            (ran.code, ran.stdout.as_slice(), ran.stderr.as_str()),
            (
                0,
                ANSWER.stdout.as_bytes(),
                format!(
                    "{NO_RUN}board: note: claude-fast failed: {why}\n\
                     board: answered by agy-std\n"
                )
                .as_str()
            )
        );
    }
}

#[test]
fn agy_review_is_credited_when_no_command_ran_and_it_answered() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    review_fixture(&a, "codex-fast");
    a.write(
        "agents.md",
        "agy-fast agy m - fast google review\ncodex-fast codex m - fast openai work\n",
    );
    let stream = concat!(
        r#"{"event":"step_update","step_update":{"state":"DONE","step_type":"tool","tool_name":"run_command","tool_info":{"output":"Duration: 2s\nCommand failed to run: read-only file system."}}}"#,
        "\n",
        r#"{"event":"result","result":{"status":"SUCCESS","response":"Looks right.\n"}}"#,
    );
    fake(
        &bin,
        "agy",
        &Fake {
            stdout: stream,
            code: 0,
        },
    );
    let ran = board(&a, &bin, &a.proj(), &["review", "1"], "");
    assert_eq!(ran.stderr, format!("{NO_RUN}board: answered by agy-fast\n"));
    assert_eq!(ran.stdout, ANSWER.stdout.as_bytes());
}

#[test]
fn review_names_a_same_supplier_fallback_and_fails_if_nobody_answers() {
    let world = World::new();
    let a = world.a();
    fs::write(a.proj().join("pending"), "patch content\n").unwrap();
    let bin = bin(&world);
    a.write(
        "agents.md",
        "claude-fast claude haiku - fast anthropic work,review,agent\ncodex-fast codex gpt - fast openai work,review,agent\n",
    );
    a.write(
        "proj/briefs/1-build.md",
        "id: 1\nstatus: started\nagent: codex-fast\n\n# Build\n\n## Task\nBuild it.\n",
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
            format!(
                "{NO_RUN}board: note: claude-fast failed: exit 1: banner and transcript\n\
                 board: answered by codex-fast\n\
                 board: note: openai is the builder's own supplier. No other supplier answered.\n"
            )
            .as_str()
        )
    );
    fake(&bin, "codex", &failure);
    assert_eq!(
        review().failed(4),
        format!(
            "{NO_RUN}board: note: claude-fast failed: exit 1: banner and transcript\n\
             board: note: codex-fast failed: exit 1: banner and transcript\n\
             board: review 1: no agent answered (claude-fast: failed; codex-fast: failed)\n"
        )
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
        "id: 1\nstatus: started\n\n# Build\n\n## Task\nBuild it.\n",
    );
    a.write(
        "proj/briefs/2-build.md",
        "id: 2\nstatus: started\nagent: gone\n\n# Build\n\n## Task\nBuild it.\n",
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
            stdout: r#"{"type":"result","subtype":"success","is_error":false,"result":"\n"}"#,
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
        "id: 1\nstatus: started\nagent: codex-fast\n\n# Build\n\n## Task\nBuild it.\n",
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
        "id: 1\nstatus: started\nagent: codex-fast\n\n# Build\n\n## Task\nBuild it.\n",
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
    fs::write(a.proj().join("pending"), "patch content\n").unwrap();
    let bin = bin(&world);
    fake(&bin, "codex", &ANSWER);
    fake(&bin, "claude", &CLAUDE_ANSWER);
    a.write(
        "agents.md",
        "builder codex m - fast openai work\nother claude m - fast anthropic agent\n",
    );
    a.write(
        "proj/briefs/1-build.md",
        "id: 1\nstatus: started\nagent: builder\n\n# Build\n\n## Task\nBuild it.\n",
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

/// A fake that counts its calls in `<name>.n`, then prints `stdout` and
/// exits with `code`.
fn counting(bin: &Path, name: &str, stdout: &str, code: i32) {
    executable(
        &bin.join(name),
        &format!(
            "#!/bin/sh\n\
             /bin/cat > /dev/null\n\
             printf 'x\\n' >> \"$0.n\"\n\
             printf '%s' {}\n\
             exit {code}\n",
            quoted(stdout)
        ),
    );
}

fn calls(bin: &Path, name: &str) -> usize {
    fs::read_to_string(bin.join(format!("{name}.n"))).map_or(0, |n| n.lines().count())
}

/// Brief 95's log: Claude's sign-in failure, in its text output.
const SIGNED_OUT: &str = "Failed to authenticate. API Error: 401 OAuth access token has expired. \
Re-authenticate to continue.\n";

/// One expired sign-in is tried once: the harness's other entries are
/// passed over with one note, and the next harness answers (brief 133).
/// Any other failure leaves them eligible.
#[test]
fn a_claude_sign_in_failure_passes_its_other_entries_over() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    a.write(
        "agents.md",
        "claude-fast claude m - fast anthropic agent\n\
         claude-std claude m - standard anthropic agent\n\
         claude-deep claude m - deep anthropic agent\n\
         codex-deep codex m - deep openai agent\n",
    );
    fake(&bin, "codex", &ANSWER);
    counting(&bin, "claude", SIGNED_OUT, 1);
    let ran = ask(&a, &bin, &["--tier", "fast"]);
    assert_eq!(
        (ran.code, ran.stdout.as_slice(), ran.stderr.as_str()),
        (
            0,
            ANSWER.stdout.as_bytes(),
            "board: note: claude-fast failed: exit 1: Failed to authenticate. API Error: 401 \
             OAuth access token has expired. Re-authenticate to continue.\n\
             board: note: claude-std, claude-deep passed over: claude failed to sign in for \
             claude-fast\n\
             board: answered by codex-deep\n"
        )
    );
    assert_eq!(calls(&bin, "claude"), 1);
    // The same text as an error result of json output.
    fs::remove_file(bin.join("claude.n")).unwrap();
    counting(
        &bin,
        "claude",
        r#"{"type":"result","subtype":"success","is_error":true,"result":"Failed to authenticate. API Error: 401 OAuth access token has expired. Re-authenticate to continue."}"#,
        1,
    );
    let ran = ask(&a, &bin, &["--tier", "fast"]);
    assert_eq!(ran.code, 0, "{ran:?}");
    assert_eq!(calls(&bin, "claude"), 1);
    // A failure that is no sign-in failure: a model can fail where
    // another answers.
    fs::remove_file(bin.join("claude.n")).unwrap();
    counting(
        &bin,
        "claude",
        "There's an issue with the selected model (m).\n",
        1,
    );
    fake(
        &bin,
        "codex",
        &Fake {
            stdout: "",
            code: 1,
        },
    );
    let ran = ask(&a, &bin, &["--tier", "fast"]);
    assert_eq!(ran.code, 4, "{ran:?}");
    assert!(!ran.stderr.contains("passed over"), "{}", ran.stderr);
    assert_eq!(calls(&bin, "claude"), 3);
}

/// Codex and Agy have no sign-in text on record: any failure of theirs,
/// Claude's text included, leaves their other entries tried.
#[test]
fn codex_and_agy_failures_leave_their_other_entries_tried() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    a.write(
        "agents.md",
        "codex-fast codex m - fast openai agent\n\
         codex-std codex m - standard openai agent\n\
         agy-fast agy m - fast google agent\n\
         agy-std agy m - standard google agent\n",
    );
    for stdout in [SIGNED_OUT, "Not logged in. Run agy login.\n"] {
        let _ = fs::remove_file(bin.join("codex.n"));
        let _ = fs::remove_file(bin.join("agy.n"));
        counting(&bin, "codex", stdout, 1);
        counting(&bin, "agy", stdout, 1);
        let ran = ask(&a, &bin, &["--tier", "fast"]);
        assert_eq!(ran.code, 4, "{ran:?}");
        assert!(!ran.stderr.contains("passed over"), "{}", ran.stderr);
        assert_eq!((calls(&bin, "codex"), calls(&bin, "agy")), (2, 2));
    }
}

/// An unwritable state directory is probed once per harness in a
/// selection, and its note names every entry it covers, once.
#[test]
fn a_one_off_probes_each_harness_s_state_once() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    let claude = a.home().join(".claude");
    world.unwritable_dir(&claude);
    a.write(
        "agents.md",
        "claude-fast claude m - fast anthropic agent\n\
         claude-std claude m - standard anthropic agent\n\
         claude-deep claude m - deep anthropic agent\n\
         codex-deep codex m - deep openai agent\n",
    );
    fake(&bin, "claude", &CLAUDE_ANSWER);
    fake(&bin, "codex", &ANSWER);
    let log = world.dir().join("probes");
    let mut command = board_command(&a, &bin, &a.proj(), &["agent", "--tier", "fast"]);
    command.env("BOARD_TEST_PROBE_LOG", &log);
    let ran = run_board(&mut command, PROMPT);
    assert_eq!(
        (ran.code, ran.stderr.as_str()),
        (
            0,
            format!(
                "board: note: claude-fast, claude-std, claude-deep passed over: {} is not \
                 writable here\nboard: answered by codex-deep\n",
                claude.display()
            )
            .as_str()
        )
    );
    // The count is a debug build's (`BOARD_TEST_PROBE_LOG`).
    if cfg!(debug_assertions) {
        let probes = fs::read_to_string(&log).unwrap();
        let mut probes: Vec<_> = probes.lines().collect();
        probes.sort();
        assert_eq!(probes, ["claude", "codex"]);
    }
    assert_eq!(args(&bin, "claude"), None);
}

/// The sign-in note names the entries passed over, not one launched
/// before the sign-in failed.
#[test]
fn a_sign_in_note_names_only_the_entries_not_yet_launched() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    a.write(
        "agents.md",
        "claude-fast claude gone - fast anthropic agent\n\
         claude-std claude m - standard anthropic agent\n\
         claude-deep claude m - deep anthropic agent\n\
         codex-deep codex m - deep openai agent\n",
    );
    fake(&bin, "codex", &ANSWER);
    executable(
        &bin.join("claude"),
        &format!(
            "#!/bin/sh\n\
             /bin/cat > /dev/null\n\
             printf 'x\\n' >> \"$0.n\"\n\
             [ \"$3\" = gone ] && {{ printf 'There is an issue with the selected model (gone).\\n'; exit 1; }}\n\
             printf '%s' {}\n\
             exit 1\n",
            quoted(SIGNED_OUT)
        ),
    );
    let ran = ask(&a, &bin, &["--tier", "fast"]);
    assert_eq!(
        (ran.code, ran.stderr.as_str()),
        (
            0,
            "board: note: claude-fast failed: exit 1: There is an issue with the selected model \
             (gone).\n\
             board: note: claude-std failed: exit 1: Failed to authenticate. API Error: 401 OAuth \
             access token has expired. Re-authenticate to continue.\n\
             board: note: claude-deep passed over: claude failed to sign in for claude-std\n\
             board: answered by codex-deep\n"
        )
    );
    assert_eq!(calls(&bin, "claude"), 2);
}
