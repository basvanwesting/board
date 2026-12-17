//! The reviewer session a review stage keeps, through the binary: `board
//! review <id>` for a worker run's build and `board review <id> --brief`
//! for a draft's fresh read (owner, 2026-12-10, talks t47 and t48).
//!
//! The harnesses are fakes, as in `tests/agents.rs`, that keep a session
//! the way the real ones do (trials of brief 115): claude takes the id it
//! is given and prints a result line, codex prints events that name its
//! thread, agy a result line that names its conversation. Each call's
//! arguments and stdin are kept by number, and a session can be lost
//! between calls.

mod common;

use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};
use std::{env, fs};

use common::{Machine, Ran, World};

/// The fakes' directory, the whole `PATH` but for git.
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

/// The start of every fake: the call's number in `n`, its arguments, stdin
/// and directory kept under that number, and `continued` set when an
/// argument is the harness's word for a session to continue.
fn recording(word: &str) -> String {
    format!(
        "#!/bin/sh\n\
         n=0\n\
         [ -f \"$0.n\" ] && read -r n < \"$0.n\"\n\
         n=$((n+1))\n\
         printf '%s\\n' \"$n\" > \"$0.n\"\n\
         printf '%s\\0' \"$@\" > \"$0.args.$n\"\n\
         /bin/cat > \"$0.stdin.$n\"\n\
         pwd > \"$0.cwd.$n\"\n\
         continued=no\n\
         json=no\n\
         for arg; do\n\
         \x20   [ \"$arg\" = {word} ] && continued=yes\n\
         \x20   [ \"$arg\" = --json ] && json=yes\n\
         done\n\
         lost=no\n\
         [ $continued = yes ] && [ -e \"$0.lost\" ] && lost=yes\n\
         answer=fresh\n\
         [ $continued = yes ] && answer=continued\n"
    )
}

fn executable(file: &Path, script: &str) {
    fs::write(file, script).unwrap();
    fs::set_permissions(file, fs::Permissions::from_mode(0o755)).unwrap();
}

/// Installs the three fakes. Each answers `fresh by <harness>` or
/// `continued by <harness>`, and fails a continue as the real one fails an
/// unknown id while `<harness>.lost` is there.
fn fakes(bin: &Path) {
    executable(
        &bin.join("claude"),
        &format!(
            "{}\
             if [ $lost = yes ]; then\n\
             \x20   printf 'No conversation found with session ID: x\\n'\n\
             \x20   exit 1\n\
             fi\n\
             printf '{{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"%s by claude\\\\n\"}}\\n' \"$answer\"\n",
            recording("--resume")
        ),
    );
    // A new thread per start, numbered by the call; a resumed turn names
    // the thread it resumed. Two agent messages: the last is the answer.
    // Without `--json` it is the plain one-off: the last message alone.
    executable(
        &bin.join("codex"),
        &format!(
            "{}\
             if [ $lost = yes ]; then\n\
             \x20   printf 'Error: thread/resume: no rollout found for thread id x\\n' >&2\n\
             \x20   exit 1\n\
             fi\n\
             if [ $json = no ]; then\n\
             \x20   printf 'plain by codex\\n'\n\
             \x20   exit 0\n\
             fi\n\
             thread=\"t-$n\"\n\
             if [ $continued = yes ]; then\n\
             \x20   for arg; do previous=$last; last=$arg; done\n\
             \x20   thread=$previous\n\
             fi\n\
             printf '{{\"type\":\"thread.started\",\"thread_id\":\"%s\"}}\\n' \"$thread\"\n\
             printf '{{\"type\":\"turn.started\"}}\\n'\n\
             printf '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"item_0\",\"type\":\"agent_message\",\"text\":\"I will read the diff first.\"}}}}\\n'\n\
             printf '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"item_1\",\"type\":\"agent_message\",\"text\":\"%s by codex\"}}}}\\n' \"$answer\"\n\
             printf '{{\"type\":\"turn.completed\",\"usage\":{{}}}}\\n'\n",
            recording("resume")
        ),
    );
    executable(
        &bin.join("agy"),
        &format!(
            "{}\
             if [ $lost = yes ]; then\n\
             \x20   printf '{{\"event\":\"result\",\"result\":{{\"conversation_id\":\"x\",\"status\":\"ERROR\",\"response\":\"\",\"error\":\"conversation \\\\\"x\\\\\" not found\"}}}}\\n'\n\
             \x20   exit 1\n\
             fi\n\
             printf '{{\"event\":\"init\",\"conversation_id\":\"c-1\",\"init\":{{\"model\":\"m\"}}}}\\n'\n\
             printf '{{\"event\":\"result\",\"result\":{{\"conversation_id\":\"c-1\",\"status\":\"SUCCESS\",\"response\":\"%s by agy\\\\n\",\"num_turns\":1}}}}\\n' \"$answer\"\n",
            recording("--conversation")
        ),
    );
}

/// How often a fake was called.
fn calls(bin: &Path, name: &str) -> usize {
    fs::read_to_string(bin.join(format!("{name}.n")))
        .map_or(0, |count| count.trim().parse().unwrap())
}

/// The arguments of a fake's `call`, counted from 1.
fn args(bin: &Path, name: &str, call: usize) -> Vec<String> {
    let text = fs::read_to_string(bin.join(format!("{name}.args.{call}"))).unwrap();
    text.strip_suffix('\0')
        .unwrap()
        .split('\0')
        .map(str::to_owned)
        .collect()
}

/// The prompt a fake's `call` was given: its stdin, or for agy the content
/// of the one message on it.
fn prompt(bin: &Path, name: &str, call: usize) -> String {
    let stdin = fs::read_to_string(bin.join(format!("{name}.stdin.{call}"))).unwrap();
    if name != "agy" {
        return stdin;
    }
    let line: serde_json::Value = serde_json::from_str(&stdin).unwrap();
    line["message"]["content"].as_str().unwrap().to_owned()
}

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

/// `board review <args>` in the project, as a worker calls it.
fn review(a: &Machine, bin: &Path, args: &[&str], input: &str) -> (i32, String, String) {
    let mut all = vec!["review"];
    all.extend_from_slice(args);
    let ran = board(a, bin, &a.proj(), &all, input);
    (ran.code, String::from_utf8(ran.stdout).unwrap(), ran.stderr)
}

fn round_dir(a: &Machine) -> PathBuf {
    a.home().join(".local/state/board/review-rounds")
}

fn rounds(a: &Machine, project: &str) -> Vec<serde_json::Value> {
    fs::read_dir(round_dir(a).join(project))
        .unwrap()
        .map(|entry| {
            let path = entry.unwrap().path();
            assert_eq!(path.extension().unwrap(), "json");
            assert!(!path.file_name().unwrap().to_str().unwrap().contains(':'));
            let record: serde_json::Value =
                serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
            assert_eq!(record["project"], project);
            assert!(record["time"].as_str().unwrap().ends_with('Z'));
            assert!(record["elapsed_ms"].as_u64().is_some());
            record
        })
        .collect()
}

fn answered(by: &str, how: &str, notes: &str) -> (i32, String, String) {
    (
        0,
        format!("{how} by {by}\n"),
        format!("{notes}board: answered by rev\n"),
    )
}

const CONTINUED: &str = "board: note: rev continued its review session\n";
const NO_SUPPLIER: &str = "board: note: review 1 --brief: no supplier is placed last\n";
const READ_PREFIX: &str = "This is a read-only one-off: change no files and make no commits, since a worker may be building in this checkout.\n\n";

fn brief(a: &Machine, id: u32, header: &str) {
    a.write(
        &format!("proj/briefs/{id}-build.md"),
        format!("id: {id}\nstatus: started\n{header}\n# Build\n\n## Task\nBuild it.\n"),
    );
}

/// One reviewer on `harness`, and a builder of another supplier.
fn roster(a: &Machine, harness: &str) {
    a.write(
        "agents.md",
        format!(
            "rev {harness} m low deep r review,agent\nbuilder claude m - fast b work\n\
             planner claude m - deep p work\n"
        ),
    );
}

fn written_draft(a: &Machine, id: u32) {
    a.write(
        &format!("proj/briefs/{id}-build.md"),
        format!(
            "id: {id}\nstatus: draft\nplanner: planner\n\n# Build\n\n\
             ## Task\nBuild it.\n## Design\nDesign.\n## Premises\nPremises.\n\
             ## Out of scope\nLimits.\n## Verification\nChecks.\n## Not doable by the worker\nNone.\n"
        ),
    );
}

#[test]
fn answered_reviews_leave_board_data_and_legacy_ledgers_alone() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    fakes(&bin);
    let state = a.home().join(".local/state/board/reviews/proj");
    a.write(
        "agents.md",
        "planner claude m - deep p work,agent\nreader codex m low deep r agent\n\
         builder claude m - fast p work\nbuild-reader agy m - fast b review\n",
    );

    for (number, verb) in [(1, "queue"), (2, "park")] {
        let id = number.to_string();
        written_draft(&a, number);
        a.board(&["sync"]).ok();
        let before = world.remote_main();
        let draft = a.board(&["show", &id]).ok();
        let (code, _, notes) = review(&a, &bin, &[&id, "--brief", "--note"], "Source");
        assert_eq!((code, notes.as_str()), (0, "board: answered by reader\n"));
        assert_eq!(a.head_of(&a.data()), before);
        assert_eq!(world.remote_main(), before);
        assert_eq!(a.board(&["show", &id]).ok(), draft);
        let ledger = state.join(format!("{id}-brief.reviewers"));
        assert!(!ledger.exists(), "{ledger:?}");
        fs::write(&ledger, "legacy-reader\n").unwrap();

        a.board(&[verb, &id]).ok();
        assert!(!a.board(&["show", &id]).ok().contains("\nplan-reviewer:"));
        assert_eq!(fs::read_to_string(&ledger).unwrap(), "legacy-reader\n");
    }

    // Started by hand, as `board run` would leave it.
    let started = a
        .board(&["show", "1"])
        .ok()
        .replacen("status: queued\n", "status: started\n", 1)
        .replacen("\n\n", "\nbuilder: builder\nrun: r1\n\n", 1);
    a.write("proj/briefs/1-build.md", &started);
    a.board(&["sync"]).ok();
    fs::write(a.proj().join("pending"), "build diff\n").unwrap();
    let before = world.remote_main();
    let (code, _, notes) = review(&a, &bin, &["1"], "");
    assert_eq!(
        (code, notes.as_str()),
        (0, "board: answered by build-reader\n")
    );
    assert_eq!(a.head_of(&a.data()), before);
    assert_eq!(world.remote_main(), before);
    assert_eq!(a.board(&["show", "1"]).ok(), started);
    let ledger = state.join("1-build.reviewers");
    assert!(!ledger.exists(), "{ledger:?}");
    fs::write(&ledger, "legacy-reviewer\n").unwrap();

    a.board_with_input(&["report", "1"], b"Built.\n").ok();
    let reported = a.board(&["show", "1"]).ok();
    assert!(!reported.contains("\nplan-reviewer:"));
    assert!(!reported.contains("\nbuild-reviewer:"));
    assert_eq!(fs::read_to_string(&ledger).unwrap(), "legacy-reviewer\n");
}

/// Build-review calls on start and resume.
fn expected(harness: &str, session: &str, a: &Machine<'_>) -> (Vec<String>, Vec<String>) {
    let words = |words: &[&str]| words.iter().map(|word| (*word).to_owned()).collect();
    let board_root = a.data();
    match harness {
        "claude" => {
            let call = |flag: &str| {
                words(&[
                    "-p",
                    "--model",
                    "m",
                    "--effort",
                    "low",
                    "--permission-mode",
                    "auto",
                    flag,
                    session,
                    "--output-format",
                    "json",
                ])
            };
            (call("--session-id"), call("--resume"))
        }
        "codex" => (
            words(&[
                "exec",
                "--approve-for-me",
                "-c",
                "sandbox_workspace_write.network_access=true",
                "-m",
                "m",
                "-c",
                "model_reasoning_effort=low",
                "--skip-git-repo-check",
                "--json",
                "-",
            ]),
            words(&[
                "exec",
                "--approve-for-me",
                "-c",
                "sandbox_workspace_write.network_access=true",
                "--skip-git-repo-check",
                "resume",
                "-m",
                "m",
                "-c",
                "model_reasoning_effort=low",
                "--json",
                session,
                "-",
            ]),
        ),
        "agy" => {
            let settings = [
                "--add-dir",
                board_root.to_str().unwrap(),
                "--settings",
                r#"{"permissions":{"allow":["command(board)","read_file(/)","write_file(/)"]}}"#,
            ];
            let start = [
                "--input-format",
                "stream-json",
                "--output-format",
                "stream-json",
                "--model",
                "m",
                "--effort",
                "low",
            ];
            (
                words(&[&start[..], &settings].concat()),
                words(&[&start[..], &["--conversation", session], &settings].concat()),
            )
        }
        other => panic!("no harness {other}"),
    }
}

/// The session a fake's start call made: claude's is the id it was given.
fn session_of(bin: &Path, harness: &str, call: usize) -> String {
    match harness {
        "claude" => {
            let args = args(bin, harness, call);
            let at = args.iter().position(|arg| arg == "--session-id").unwrap();
            args[at + 1].clone()
        }
        "codex" => format!("t-{call}"),
        _ => "c-1".to_owned(),
    }
}

/// Per harness, the build review of one worker run: the first call starts
/// a session, a follow-up continues it with the same build permissions and
/// the current note and diff, `--fresh` selects afresh, and a session the
/// harness lost costs a note, not the review.
#[test]
fn each_harness_continues_its_build_review_with_the_current_input() {
    for harness in ["claude", "codex", "agy"] {
        let world = World::new();
        let a = world.a();
        let bin = bin(&world);
        fakes(&bin);
        roster(&a, harness);
        brief(&a, 1, "builder: builder\nrun: r1\n");
        fs::write(a.proj().join("pending"), "first\n").unwrap();

        assert_eq!(
            review(&a, &bin, &["1"], ""),
            answered(harness, "fresh", ""),
            "{harness}"
        );
        let session = session_of(&bin, harness, 1);
        let expected = |session: &str| expected(harness, session, &a);
        assert_eq!(args(&bin, harness, 1), expected(&session).0, "{harness}");
        let first = prompt(&bin, harness, 1);
        assert!(first.contains("+first"), "{first}");
        assert!(!first.contains("continues your earlier review"), "{first}");

        // Round two: the diff changed and the builder says what it did.
        fs::write(a.proj().join("pending"), "second\n").unwrap();
        assert_eq!(
            review(&a, &bin, &["1", "--note"], "Fixed finding 1."),
            answered(harness, "continued", CONTINUED),
            "{harness}"
        );
        assert_eq!(args(&bin, harness, 2), expected(&session).1, "{harness}");
        let second = prompt(&bin, harness, 2);
        for part in [
            "This continues your earlier review in this session.",
            "Change no tracked file and commit nothing.",
            "## Task\nBuild it.",
            "Fixed finding 1.",
            "+second",
        ] {
            assert!(second.contains(part), "{harness}: no {part} in {second}");
        }
        assert!(!second.contains("+first"), "{harness}: {second}");
        assert!(!second.contains("This is a read-only one-off"), "{second}");
        assert_eq!(
            fs::read_to_string(bin.join(format!("{harness}.cwd.2"))).unwrap(),
            format!("{}\n", a.proj().display())
        );

        // Another reviewer on request: a new session, which the next call
        // continues in place of the first.
        assert_eq!(
            review(&a, &bin, &["1", "--fresh"], ""),
            answered(harness, "fresh", ""),
            "{harness}"
        );
        let renewed = session_of(&bin, harness, 3);
        assert_eq!(args(&bin, harness, 3), expected(&renewed).0);
        if harness != "agy" {
            assert_ne!(renewed, session, "{harness}");
        }
        assert_eq!(
            review(&a, &bin, &["1"], ""),
            answered(harness, "continued", CONTINUED),
            "{harness}"
        );
        assert_eq!(args(&bin, harness, 4), expected(&renewed).1);

        // The harness no longer has the session: the continue fails, the
        // selection starts over and its answer is the review.
        fs::write(bin.join(format!("{harness}.lost")), "").unwrap();
        let (code, stdout, stderr) = review(&a, &bin, &["1"], "");
        assert_eq!(
            (code, stdout.as_str()),
            (0, format!("fresh by {harness}\n").as_str()),
            "{harness}: {stderr}"
        );
        let (failed, answered_by) = stderr.split_once('\n').unwrap();
        assert!(
            failed.starts_with("board: note: rev failed to continue its review session: "),
            "{harness}: {stderr}"
        );
        assert!(
            ["not found", "No conversation found", "no rollout found"]
                .iter()
                .any(|why| failed.contains(why)),
            "{harness}: {stderr}"
        );
        assert_eq!(answered_by, "board: answered by rev\n");
        assert_eq!(calls(&bin, harness), 6, "{harness}");
        assert_eq!(args(&bin, harness, 5), expected(&renewed).1);
        let last = session_of(&bin, harness, 6);
        assert_eq!(args(&bin, harness, 6), expected(&last).0);
        let fresh = prompt(&bin, harness, 6);
        assert!(!fresh.contains("continues your earlier review"), "{fresh}");

        // A large diff (> 200 KB) omits the diff from the live prompt, directs
        // the reviewer to inspect the checkout directly, keeps the usual build
        // permissions, and accepts the answer without any token prefix.
        fs::remove_file(bin.join(format!("{harness}.lost"))).unwrap();
        let mut large = "large diff line\n".repeat(16_000);
        large.push_str("DISTINCTIVE_LARGE_MARKER\n");
        fs::write(a.proj().join("pending"), &large).unwrap();
        assert_eq!(
            review(&a, &bin, &["1"], ""),
            answered(harness, "continued", CONTINUED),
            "{harness}"
        );
        assert_eq!(args(&bin, harness, 7), expected(&last).1);
        let large_prompt = prompt(&bin, harness, 7);
        assert!(
            large_prompt.contains("git diff --cached HEAD")
                && large_prompt.contains("`git diff`")
                && large_prompt.contains("git status"),
            "{harness}: {large_prompt}"
        );
        assert!(
            !large_prompt.contains("DISTINCTIVE_LARGE_MARKER"),
            "{harness}: {large_prompt}"
        );
        let rounds = rounds(&a, "proj");
        assert_eq!(rounds.len(), 6, "{harness}: {rounds:?}");
        for round in &rounds {
            assert_eq!(round["brief"], 1);
            assert_eq!(round["stage"], "build");
            assert_eq!(round["run"], "r1");
            assert_eq!(round["reviewer"], "rev");
            let how = if round["continued"].as_bool().unwrap() {
                "continued"
            } else {
                "fresh"
            };
            assert_eq!(round["answer"], format!("{how} by {harness}"));
        }
        assert_eq!(
            rounds
                .iter()
                .filter(|round| round["continued"] == true)
                .count(),
            3
        );
        assert_eq!(
            rounds
                .iter()
                .filter(|round| round["note"] == "Fixed finding 1.")
                .count(),
            1
        );
    }
}

#[test]
fn each_draft_read_keeps_reader_permissions_on_follow_up() {
    for harness in ["claude", "codex", "agy"] {
        let world = World::new();
        let a = world.a();
        let bin = bin(&world);
        fakes(&bin);
        roster(&a, harness);
        written_draft(&a, 1);
        for (call, how, notes) in [(1, "fresh", ""), (2, "continued", CONTINUED)] {
            assert_eq!(
                review(
                    &a,
                    &bin,
                    &["1", "--brief", "--note", "--not-supplier", "p"],
                    "Read this."
                ),
                answered(harness, how, notes)
            );
            let args = args(&bin, harness, call);
            let permission = match harness {
                "claude" => ["--permission-mode", "auto"],
                "codex" => ["-s", "read-only"],
                _ => [
                    "--settings",
                    r#"{"permissions":{"allow":["read_file(/)"]}}"#,
                ],
            };
            assert!(args.windows(2).any(|p| p == permission), "{args:?}");
            assert!(prompt(&bin, harness, call).starts_with(READ_PREFIX));
        }
        let rounds = rounds(&a, "proj");
        assert_eq!(rounds.len(), 2);
        for continued in [false, true] {
            assert!(
                rounds.iter().any(|round| {
                    round["stage"] == "brief"
                        && round["continued"] == continued
                        && round["note"] == "Read this."
                        && round["run"].is_null()
                }),
                "{harness}: {rounds:?}"
            );
        }
    }
}

/// A session is one project's, one brief's, one stage's and one worker
/// run's: a call outside that scope starts afresh and leaves the kept
/// session to its own scope.
#[test]
fn a_session_is_not_continued_for_another_brief_stage_run_or_project() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    fakes(&bin);
    roster(&a, "codex");
    brief(&a, 1, "builder: builder\nrun: r1\n");
    brief(&a, 2, "builder: builder\nrun: r1\n");
    fs::write(a.proj().join("pending"), "first\n").unwrap();
    let fresh = || answered("codex", "fresh", "");
    let continued = || answered("codex", "continued", CONTINUED);
    let thread = |call: usize| {
        let args = args(&bin, "codex", call);
        args.contains(&"resume".to_owned())
            .then(|| args[args.len() - 2].clone())
    };

    assert_eq!(review(&a, &bin, &["1"], ""), fresh());
    // Another brief, of the same builder and run id.
    assert_eq!(review(&a, &bin, &["2"], ""), fresh());
    assert_eq!(thread(2), None);
    // The other stage of the same brief, and its own follow-up.
    let draft = ["1", "--brief", "--note", "--not-supplier", "p"];
    assert_eq!(review(&a, &bin, &draft, "Read the draft."), fresh());
    assert_eq!(thread(3), None);
    assert_eq!(review(&a, &bin, &draft, "Read it again."), continued());
    assert_eq!(thread(4).as_deref(), Some("t-3"));
    // Each kept its own.
    assert_eq!(review(&a, &bin, &["1"], ""), continued());
    assert_eq!(thread(5).as_deref(), Some("t-1"));
    assert_eq!(review(&a, &bin, &["2"], ""), continued());
    assert_eq!(thread(6).as_deref(), Some("t-2"));

    // A restart: the same worker agent, a new run.
    brief(&a, 1, "builder: builder\nrun: r2\n");
    assert_eq!(review(&a, &bin, &["1"], ""), fresh());
    assert_eq!(thread(7), None);
    assert_eq!(review(&a, &bin, &["1"], ""), continued());
    assert_eq!(thread(8).as_deref(), Some("t-7"));
    // The draft's reader is no run's.
    assert_eq!(review(&a, &bin, &draft, "And again."), continued());
    assert_eq!(thread(9).as_deref(), Some("t-3"));

    // Another project with a brief of the same number, builder and run.
    let other = a.repository("Work/other");
    a.git(&other, ["commit", "-q", "--allow-empty", "-m", "start"]);
    a.write(
        "other/briefs/1-build.md",
        "id: 1\nstatus: started\nbuilder: builder\nrun: r2\n\n# Build\n\n## Task\nBuild it.\n",
    );
    fs::write(other.join("pending"), "first\n").unwrap();
    let ran = board(&a, &bin, &other, &["review", "1"], "");
    assert_eq!(
        (ran.code, ran.stdout.as_slice(), ran.stderr.as_str()),
        (0, &b"fresh by codex\n"[..], "board: answered by rev\n")
    );
    assert_eq!(thread(10), None);
    assert_eq!(review(&a, &bin, &["1"], ""), continued());
    assert_eq!(thread(11).as_deref(), Some("t-7"));
    let records = rounds(&a, "proj");
    for (stage, run, count) in [("build", "r1", 2), ("build", "r2", 3), ("brief", "r1", 2)] {
        assert_eq!(
            records
                .iter()
                .filter(|round| {
                    round["brief"] == 1 && round["stage"] == stage && round["run"] == run
                })
                .count(),
            count
        );
    }
    assert_eq!(rounds(&a, "other").len(), 1);
}

/// Without `run:` nothing tells a session from an earlier run's: every
/// call is the plain one-off, said in a note, and none is continued.
#[test]
fn a_build_review_without_a_run_id_keeps_no_session() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    fakes(&bin);
    roster(&a, "codex");
    brief(&a, 1, "builder: builder\nrun: r1\n");
    fs::write(a.proj().join("pending"), "first\n").unwrap();
    assert_eq!(review(&a, &bin, &["1"], ""), answered("codex", "fresh", ""));

    brief(&a, 1, "builder: builder\n");
    let plain = [
        "exec",
        "--approve-for-me",
        "-c",
        "sandbox_workspace_write.network_access=true",
        "-m",
        "m",
        "-c",
        "model_reasoning_effort=low",
        "--ephemeral",
        "--skip-git-repo-check",
        "-",
    ];
    for call in [2, 3] {
        assert_eq!(
            review(&a, &bin, &["1"], ""),
            answered(
                "codex",
                "plain",
                "board: note: review 1: its header has no `run:`, so no review session is kept\n"
            )
        );
        assert_eq!(args(&bin, "codex", call), plain);
    }
    // The calls without a run id left the record of run `r1` alone: it is
    // still that run's when the header names it again.
    brief(&a, 1, "builder: builder\nrun: r1\n");
    assert_eq!(
        review(&a, &bin, &["1"], ""),
        answered("codex", "continued", CONTINUED)
    );
    let resumed = args(&bin, "codex", 4);
    assert_eq!(resumed[resumed.len() - 2], "t-1");
    let rounds = rounds(&a, "proj");
    assert_eq!(rounds.len(), 4);
    let without_run: Vec<_> = rounds
        .iter()
        .filter(|round| round["run"].is_null())
        .collect();
    assert_eq!(without_run.len(), 2);
    assert!(without_run.iter().all(|round| {
        round["reviewer"] == "rev"
            && round["continued"] == false
            && round["answer"] == "plain by codex"
    }));
}

#[test]
fn an_unwritable_round_directory_does_not_cost_the_answer_or_session() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    fakes(&bin);
    roster(&a, "codex");
    brief(&a, 1, "builder: builder\nrun: r1\n");
    fs::write(a.proj().join("pending"), "first\n").unwrap();
    let dir = round_dir(&a);
    fs::create_dir_all(dir.parent().unwrap()).unwrap();
    fs::write(&dir, "occupied").unwrap();

    let (code, stdout, stderr) = review(&a, &bin, &["1"], "");
    assert_eq!((code, stdout.as_str()), (0, "fresh by codex\n"));
    assert!(
        stderr.contains("could not save the review round"),
        "{stderr}"
    );
    assert_eq!(fs::read_to_string(&dir).unwrap(), "occupied");
    fs::remove_file(dir).unwrap();
    assert_eq!(
        review(&a, &bin, &["1"], ""),
        answered("codex", "continued", CONTINUED)
    );
    let rounds = rounds(&a, "proj");
    assert_eq!(rounds.len(), 1);
    assert_eq!(rounds[0]["continued"], true);
}

/// The fresh read of a draft: a deep reader, the planner's supplier last,
/// the caller's prompt whole, in the calling directory.
#[test]
fn a_brief_review_asks_a_deep_reader_with_the_planner_s_supplier_last() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    fakes(&bin);
    a.write(
        "agents.md",
        "own claude m - deep p agent\n\
         shallow agy m - standard r agent\n\
         reviewer agy m - deep r review\n\
         rev codex m low deep r agent\n",
    );
    a.write("proj/briefs/1-plan.md", "id: 1\nstatus: draft\n\n# Plan\n");
    let cwd = a.proj().join("sub");
    fs::create_dir(&cwd).unwrap();
    let draft = ["review", "1", "--brief", "--note", "--not-supplier", "p"];
    let ran = board(&a, &bin, &cwd, &draft, "Source and draft.\n");
    assert_eq!(
        (ran.code, ran.stdout.as_slice(), ran.stderr.as_str()),
        (0, &b"fresh by codex\n"[..], "board: answered by rev\n")
    );
    assert_eq!(calls(&bin, "claude") + calls(&bin, "agy"), 0);
    let first = prompt(&bin, "codex", 1);
    assert!(first.contains("## Draft at "));
    assert!(first.ends_with("\n\nSource and draft.\n"));
    assert_eq!(
        fs::read_to_string(bin.join("codex.cwd.1")).unwrap(),
        format!("{}\n", cwd.display())
    );
    let ran = board(&a, &bin, &cwd, &draft, "Source and the draft as fixed.\n");
    assert_eq!(
        (ran.code, ran.stdout.as_slice(), ran.stderr.as_str()),
        (
            0,
            &b"continued by codex\n"[..],
            format!("{CONTINUED}board: answered by rev\n").as_str()
        )
    );
    let second = prompt(&bin, "codex", 2);
    assert!(
        second.strip_prefix(READ_PREFIX).is_some_and(
            |text| text.starts_with("This continues your earlier review in this session.")
        ),
        "{second}"
    );
    // Follow-up in a kept session sends CONTINUED + the full current prompt and note.
    assert!(
        second.contains("## Draft at ")
            && second.ends_with("## Planner's note\n\nChat Source (verbatim, marked by speaker), worker tier, or earlier findings and resolutions.\n\nSource and the draft as fixed.\n"),
        "{second}"
    );

    // The planner's own supplier, when no other answers: named as such.
    fs::remove_file(bin.join("codex")).unwrap();
    let ran = board(
        &a,
        &bin,
        &cwd,
        &[
            "review",
            "1",
            "--brief",
            "--note",
            "--fresh",
            "--not-supplier",
            "p",
        ],
        "Source and draft.\n",
    );
    assert_eq!(
        (ran.code, ran.stdout.as_slice(), ran.stderr.as_str()),
        (
            0,
            &b"fresh by claude\n"[..],
            "board: note: rev passed over: codex is not installed\n\
             board: answered by own\n\
             board: note: p is the draft read's last-placed supplier. No other supplier answered.\n"
        )
    );
    let ran = board(&a, &bin, &cwd, &draft, "Follow-up.");
    assert_eq!(
        (ran.code, ran.stdout.as_slice(), ran.stderr.as_str()),
        (
            0,
            &b"continued by claude\n"[..],
            "board: answered by own\n\
             board: note: p is the draft read's last-placed supplier. Continued this reviewer's session.\n"
        )
    );

    // Refused before any reader starts: no such brief, and no prompt.
    let calls_before = calls(&bin, "claude");
    let missing = board(
        &a,
        &bin,
        &cwd,
        &["review", "9", "--brief", "--note"],
        "Source.\n",
    );
    assert_eq!(missing.code, 1, "{}", missing.stderr);
    assert!(
        missing.stderr.contains("review 9 --brief"),
        "{}",
        missing.stderr
    );
    let empty = board(&a, &bin, &cwd, &["review", "1", "--brief"], "");
    assert_eq!(empty.code, 2, "{}", empty.stderr);
    assert!(empty.stderr.contains("--source") && empty.stderr.contains("--note"));
    assert_eq!(calls(&bin, "claude"), calls_before);
}

#[test]
fn draft_supplier_uses_the_flag_then_header_then_environment() {
    let world = World::with_planner();
    let a = world.a();
    let bin = bin(&world);
    fakes(&bin);
    a.write(
        "agents.md",
        "planner claude m - deep p agent\nrev codex m low deep r agent\n",
    );
    for (number, header, flags, name) in [
        (1, "", &[][..], "rev"),
        (2, "planner: rev\n", &[][..], "planner"),
        (3, "planner: rev\n", &["--not-supplier", "p"][..], "rev"),
        (4, "", &["--not-supplier", "r"][..], "planner"),
    ] {
        a.write(
            &format!("proj/briefs/{number}-plan.md"),
            format!("id: {number}\nstatus: draft\n{header}\n# Plan\n"),
        );
        let id = number.to_string();
        let args = [&[id.as_str(), "--brief", "--note"][..], flags].concat();
        let (code, _, notes) = review(&a, &bin, &args, "Source");
        assert_eq!((code, notes), (0, format!("board: answered by {name}\n")));
    }
    let before = calls(&bin, "codex") + calls(&bin, "claude");
    let (code, answer, notes) = review(
        &a,
        &bin,
        &["1", "--brief", "--note", "--not-supplier", "missing"],
        "Source",
    );
    assert_eq!(code, 1, "{notes}");
    assert!(answer.is_empty());
    assert!(notes.contains("supplier `missing` is unknown"), "{notes}");
    assert_eq!(calls(&bin, "codex") + calls(&bin, "claude"), before);

    fs::remove_file(a.data().join("agents.md")).unwrap();
    let (code, packet, notes) = review(
        &a,
        &bin,
        &["1", "--brief", "--note", "--not-supplier", "r", "--prompt"],
        "Source",
    );
    assert_eq!(code, 0, "{notes}");
    assert!(packet.contains("## Draft at "));
    assert_eq!(calls(&bin, "codex") + calls(&bin, "claude"), before);
}

#[test]
fn draft_packet_reads_source_chains_and_the_stored_draft() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    fakes(&bin);
    roster(&a, "codex");
    let draft_path = "proj/briefs/1-plan.md";
    let draft = "id: 1\nstatus: draft\ntier: deep\n\n# Stored draft\n";
    a.write(draft_path, draft);
    let records = [
        ("t2", "talks/t2.md", "from: b3", "Source talk"),
        (
            "b3",
            "backlog/b3.md",
            "group: Default\nfrom: c4",
            "Source backlog",
        ),
        (
            "c4",
            "chores/c4.md",
            "group: Default\nfrom: 5",
            "Source chore",
        ),
        (
            "5",
            "briefs/done/5-found.md",
            "status: filed\nfrom: b3",
            "Source brief",
        ),
        (
            "t6",
            "talks/t6.md",
            "from: c99",
            "Source with deleted ancestor",
        ),
    ];
    for (id, path, header, title) in records {
        a.write(
            &format!("proj/{path}"),
            format!("id: {id}\n{header}\n\n# {title}\n"),
        );
    }
    let args = [
        "1", "--brief", "--source", "t2", "--source", "c4", "--source", "t6", "--note",
    ];
    let note = "owner: chat context\nEarlier finding: fixed.";
    let mut preview_args = args.to_vec();
    preview_args.push("--prompt");
    let (code, preview, stderr) = review(&a, &bin, &preview_args, note);
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(calls(&bin, "codex"), 0);
    assert!(!round_dir(&a).exists());

    assert_eq!(
        review(&a, &bin, &args, note),
        answered("codex", "fresh", NO_SUPPLIER)
    );
    let packet = prompt(&bin, "codex", 1);
    assert_eq!(packet.strip_prefix(READ_PREFIX), Some(preview.as_str()));
    // Task is no longer a verbatim copy with attribution lines.
    for gone in [
        "attribution",
        "Prompt",
        "**Finding:**",
        "the Finding",
        "Zero planner prose",
    ] {
        assert!(!packet.contains(gone), "{gone} in packet:\n{packet}");
    }
    let mut remaining = packet.as_str();
    let mut after = |part: &str| {
        remaining = remaining
            .split_once(part)
            .unwrap_or_else(|| panic!("missing or out of order: {part}\n{packet}"))
            .1;
    };
    for part in [
        "Edit nothing. Run nothing writing worker state",
        "Read `git show HEAD:<path>` if the tree is dirty",
        "1. Design adds beyond or contradicts Source",
        "2. A Premise fails at HEAD",
        "3. Verification would pass with the change wrong.",
        "4. `Task` states a need or reason Source lacks, omits one Source states, or contains design.",
        "5. *(Finding-based parked brief with no design talk)*",
        "6. The brief asks for a worker tier too low for the work. The requested tier is deep.",
        "## Definitions\n\n- **Source:** what the owner said or a worker's report found, as board's records below or the planner's note give it, with questions and answers marked by speaker.\n",
        "- **Task:** the need and its reason in the planner's words, with no design; a light brief's Task is pasted from Source as it is.\n\n",
    ] {
        after(part);
    }
    for (id, ..) in records {
        let heading = format!("## Source {id}\n\n");
        assert_eq!(packet.matches(&heading).count(), 1);
        after(&heading);
        let shown = board(&a, &bin, &a.proj(), &["show", id], "");
        assert_eq!(shown.code, 0, "{}", shown.stderr);
        after(std::str::from_utf8(&shown.stdout).unwrap());
    }
    after("Source c99 is no longer on the board.");
    after(&format!(
        "## Draft at {}\n\n",
        a.data().join(draft_path).display()
    ));
    after(draft);
    after("## Planner's note\n\n");
    after(note);

    a.write(
        draft_path,
        draft
            .replace("tier: deep\n", "")
            .replace("Stored draft", "Revised draft"),
    );
    assert_eq!(
        review(&a, &bin, &args, "owner: tier fast"),
        answered("codex", "continued", &format!("{NO_SUPPLIER}{CONTINUED}"))
    );
    let revised = prompt(&bin, "codex", 2);
    assert!(
        revised.ends_with(
            &preview
                .replace(
                    "tier is deep.",
                    "tier is standard unless the planner's note names another tier."
                )
                .replace("tier: deep\n", "")
                .replace("Stored draft", "Revised draft")
                .replace(note, "owner: tier fast")
        )
    );

    let (code, _, stderr) = review(&a, &bin, &["1", "--source", "t2"], "");
    assert_eq!(code, 2, "{stderr}");
    assert!(stderr.contains("--brief"), "{stderr}");
    let (code, _, stderr) = review(&a, &bin, &["1", "--brief", "--source", "c99"], "");
    assert_eq!(code, 1, "{stderr}");
    assert!(stderr.contains("Source c99"), "{stderr}");
    assert_eq!(calls(&bin, "codex"), 2);
}

#[test]
fn draft_read_with_a_source_and_no_note_does_not_wait_for_stdin() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    fakes(&bin);
    roster(&a, "codex");
    brief(&a, 1, "");
    brief(&a, 2, "");
    let mut child = a
        .command()
        .env("PATH", &bin)
        .args(["review", "1", "--brief", "--source", "2"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let open = child.stdin.take().unwrap();
    let (send, receive) = std::sync::mpsc::channel();
    let waiter = std::thread::spawn(move || send.send(child.wait_with_output()).unwrap());
    let result = receive.recv_timeout(std::time::Duration::from_secs(3));
    drop(open);
    waiter.join().unwrap();
    let output = result.expect("draft read waited for EOF").unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"fresh by codex\n");
    let packet = prompt(&bin, "codex", 1);
    assert!(packet.contains("## Source 2\n\nid: 2"));
    assert!(packet.contains("The requested tier is standard."));
    assert!(!packet.contains("## Planner's note"));
}

#[test]
fn report_review_checks_cited_evidence_with_or_without_a_diff() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    fakes(&bin);
    roster(&a, "codex");
    let file = "proj/briefs/1-build.md";
    brief(&a, 1, "builder: builder\nrun: r1\n");
    let body = a.file(file).unwrap();
    let mut body = String::from_utf8(body).unwrap();
    body.push_str("\n## Design\nprivate design\n\n## Amendments\nCheck the log.\n\n## Out of scope\nDeploy.\n\n## Not doable by the worker\nRestart production.\n");
    a.write(file, body);
    let report = "The investigated command failed. See log.txt.";
    let (code, preview, stderr) = review(&a, &bin, &["1", "--report", "--prompt"], report);
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(calls(&bin, "codex"), 0);
    assert!(!round_dir(&a).exists());

    assert_eq!(
        review(&a, &bin, &["1", "--report"], report),
        answered("codex", "fresh", "")
    );
    let packet = prompt(&bin, "codex", 1);
    assert_eq!(packet, preview);
    assert!(packet.starts_with("Project proj, brief 1: Build. `board show 1`"));
    for expected in [
        "Review the draft report against the Task and any Amendments.",
        "claims are borne out by the evidence it cites (files, commands and logs)",
        "whether it answers the Task",
        "## Task\nBuild it.",
        "## Amendments\nCheck the log.",
        "## Out of scope\nDeploy.",
        "## Not doable by the worker\nRestart production.",
        "## Draft report\n\nThe investigated command failed. See log.txt.",
    ] {
        assert!(packet.contains(expected), "{expected}: {packet}");
    }
    assert!(!packet.contains("private design"));
    assert!(!packet.contains("Pending diff"));

    fs::write(a.proj().join("trace.txt"), "pending trace\n").unwrap();
    let revised = "Revised report.\n\nFinding: cited the trace. Resolution: verified.";
    assert_eq!(
        review(&a, &bin, &["1", "--report"], revised),
        answered("codex", "continued", CONTINUED)
    );
    let second = prompt(&bin, "codex", 2);
    assert!(second.contains(revised));
    assert!(second.contains("Pending diff against HEAD"));
    assert!(second.contains("diff --git a/trace.txt b/trace.txt"));
    assert!(second.contains("+pending trace\n"));
    for (args, input, expected) in [
        (&["1", "--report", "--note"][..], report, "--note"),
        (&["1", "--report", "--brief"][..], report, "--brief"),
        (&["1", "--report"][..], " \n", "no text on stdin"),
    ] {
        let (code, _, stderr) = review(&a, &bin, args, input);
        assert_eq!(code, 2, "{stderr}");
        assert!(stderr.contains(expected), "{stderr}");
    }
    assert_eq!(calls(&bin, "codex"), 2);
    let rounds = rounds(&a, "proj");
    assert_eq!(rounds.len(), 2);
    for (note, continued) in [(report, false), (revised, true)] {
        assert!(rounds.iter().any(|round| {
            round["stage"] == "build" && round["note"] == note && round["continued"] == continued
        }));
    }
}

/// The kept reviewer left the roster's selection: a note, and a fresh one.
#[test]
fn a_kept_reviewer_no_longer_eligible_is_replaced_by_a_fresh_selection() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    fakes(&bin);
    roster(&a, "codex");
    brief(&a, 1, "builder: builder\nrun: r1\n");
    fs::write(a.proj().join("pending"), "first\n").unwrap();
    assert_eq!(review(&a, &bin, &["1"], ""), answered("codex", "fresh", ""));
    a.write(
        "agents.md",
        "rev codex m low deep r agent\nnext agy m low deep r review\nbuilder claude m - fast b work\n",
    );
    assert_eq!(
        review(&a, &bin, &["1"], ""),
        (
            0,
            "fresh by agy\n".to_owned(),
            "board: note: rev kept a review session but is no longer eligible, so selecting afresh\n\
             board: answered by next\n"
                .to_owned()
        )
    );
    assert_eq!(calls(&bin, "codex"), 1);
}

/// `--fresh` asks for another reviewer, so the one that answered before
/// goes after the others: a new draw alone would pick it again whenever
/// it is the only entry at the lowest fitting tier.
#[test]
fn fresh_asks_the_other_reviewers_before_the_one_that_answered() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    fakes(&bin);
    a.write(
        "agents.md",
        "low codex m low fast r review\nhigh agy m low deep s review\n\
         own claude m - deep b review\nbuilder claude m - fast b work\n",
    );
    brief(&a, 1, "builder: builder\nrun: r1\n");
    fs::write(a.proj().join("pending"), "first\n").unwrap();
    let by = |harness: &str, name: &str, how: &str, notes: &str| {
        (
            0,
            format!("{how} by {harness}\n"),
            format!("{notes}board: answered by {name}\n"),
        )
    };
    assert_eq!(
        review(&a, &bin, &["1"], ""),
        by("codex", "low", "fresh", "")
    );
    for _ in 0..3 {
        assert_eq!(
            review(&a, &bin, &["1", "--fresh"], ""),
            by("agy", "high", "fresh", "")
        );
        assert_eq!(
            review(&a, &bin, &["1"], ""),
            by(
                "agy",
                "high",
                "continued",
                "board: note: high continued its review session\n"
            )
        );
        assert_eq!(
            review(&a, &bin, &["1", "--fresh"], ""),
            by("codex", "low", "fresh", "")
        );
    }
    // The builder's own supplier stays the last resort.
    assert_eq!(calls(&bin, "claude"), 0);
    let rounds = rounds(&a, "proj");
    for (reviewer, continued, count) in [("low", false, 4), ("high", false, 3), ("high", true, 3)] {
        assert_eq!(
            rounds
                .iter()
                .filter(|round| {
                    round["reviewer"] == reviewer && round["continued"] == continued
                })
                .count(),
            count
        );
    }
}

/// The kept reviewer cannot start: noted and counted once, not once for
/// its session and once more for its place in the selection. And a
/// reviewer whose continue and fresh try both fail is named for each.
#[test]
fn a_kept_reviewer_that_cannot_start_is_passed_over_once() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    fakes(&bin);
    roster(&a, "codex");
    brief(&a, 1, "builder: builder\nrun: r1\n");
    fs::write(a.proj().join("pending"), "first\n").unwrap();
    assert_eq!(review(&a, &bin, &["1"], ""), answered("codex", "fresh", ""));

    executable(
        &bin.join("codex"),
        "#!/bin/sh\n/bin/cat > /dev/null\nexit 1\n",
    );
    assert_eq!(
        review(&a, &bin, &["1"], ""),
        (
            4,
            String::new(),
            "board: note: rev failed to continue its review session: exit 1\n\
             board: note: rev failed: exit 1\n\
             board: review 1: no agent answered (rev (continuing): failed; rev: failed)\n"
                .to_owned()
        )
    );
    // Once too when another entry is passed over between its two places:
    // `first` is of a lower tier, so it comes before `rev` in the order.
    a.write(
        "agents.md",
        "first agy m low fast s review\nrev codex m low deep r review,agent\n\
         builder claude m - fast b work\n",
    );
    fs::remove_file(bin.join("codex")).unwrap();
    fs::remove_file(bin.join("agy")).unwrap();
    assert_eq!(
        review(&a, &bin, &["1"], ""),
        (
            4,
            String::new(),
            "board: note: rev passed over: codex is not installed\n\
             board: note: first passed over: agy is not installed\n\
             board: review 1: no agent answered (rev: codex is not installed; \
             first: agy is not installed)\n"
                .to_owned()
        )
    );
}

/// A follow-up in a kept session where only the note changes continues the
/// same harness session with `CONTINUED` + the full current prompt + new note,
/// writes no `digest:` line to the session file, and still continues an
/// existing session file seeded with an old `digest:` line (brief 145).
#[test]
fn follow_up_in_a_kept_session_resends_full_prompt_without_digest() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    fakes(&bin);
    roster(&a, "codex");
    written_draft(&a, 1);
    brief(&a, 2, "");
    let reviews = a.home().join(".local/state/board/reviews/proj");
    let thread = |call: usize| {
        let args = args(&bin, "codex", call);
        args.contains(&"resume".to_owned())
            .then(|| args[args.len() - 2].clone())
    };
    let fresh = || answered("codex", "fresh", "");
    let continued = || answered("codex", "continued", CONTINUED);

    // 1. Draft review (`--brief`): only the note changes across follow-ups.
    let draft_args = [
        "1",
        "--brief",
        "--source",
        "2",
        "--note",
        "--not-supplier",
        "p",
    ];
    assert_eq!(review(&a, &bin, &draft_args, "First note."), fresh());
    let draft_record = reviews.join("1-brief");
    let stored = fs::read_to_string(&draft_record).unwrap();
    assert!(!stored.contains("digest:"), "{stored}");

    assert_eq!(review(&a, &bin, &draft_args, "Second note."), continued());
    assert_eq!(thread(2).as_deref(), Some("t-1"));
    let second = prompt(&bin, "codex", 2);
    for part in [
        "This continues your earlier review in this session.",
        "## Source 2\n\nid: 2",
        "## Draft at ",
        "## Design\nDesign.",
        "Second note.",
    ] {
        assert!(second.contains(part), "missing {part} in {second}");
    }
    assert!(
        !fs::read_to_string(&draft_record)
            .unwrap()
            .contains("digest:")
    );

    // Existing session file seeded with a legacy `digest:` line still continues
    // and drops `digest:` when rewritten.
    let with_legacy_digest = format!("{stored}digest: 0123456789abcdef0123456789abcdef\n");
    fs::write(&draft_record, &with_legacy_digest).unwrap();
    assert_eq!(review(&a, &bin, &draft_args, "Third note."), continued());
    assert_eq!(thread(3).as_deref(), Some("t-1"));
    let third = prompt(&bin, "codex", 3);
    assert!(
        third.contains("This continues your earlier review in this session.")
            && third.contains("## Source 2\n\nid: 2")
            && third.contains("## Draft at ")
            && third.ends_with("Third note."),
        "{third}"
    );
    assert!(
        !fs::read_to_string(&draft_record)
            .unwrap()
            .contains("digest:")
    );

    // 2. Build review: only the note changes across follow-ups.
    brief(&a, 1, "builder: builder\nrun: r1\n");
    fs::write(a.proj().join("pending"), "first\n").unwrap();
    assert_eq!(review(&a, &bin, &["1"], ""), fresh());
    let build_record = reviews.join("1-build");
    let stored = fs::read_to_string(&build_record).unwrap();
    assert!(!stored.contains("digest:"), "{stored}");

    assert_eq!(
        review(&a, &bin, &["1", "--note"], "Fixed finding 1."),
        continued()
    );
    assert_eq!(thread(5).as_deref(), Some("t-4"));
    let fifth = prompt(&bin, "codex", 5);
    for part in [
        "This continues your earlier review in this session.",
        "## Task\nBuild it.",
        "+first",
        "Fixed finding 1.",
    ] {
        assert!(fifth.contains(part), "missing {part} in {fifth}");
    }
    assert!(
        !fs::read_to_string(&build_record)
            .unwrap()
            .contains("digest:")
    );

    // Legacy `digest:` line on build session record still continues and is stripped.
    let with_legacy_digest = format!("{stored}digest: fedcba9876543210fedcba9876543210\n");
    fs::write(&build_record, &with_legacy_digest).unwrap();
    assert_eq!(
        review(&a, &bin, &["1", "--note"], "Draft commit message."),
        continued()
    );
    assert_eq!(thread(6).as_deref(), Some("t-4"));
    let sixth = prompt(&bin, "codex", 6);
    assert!(
        sixth.contains("This continues your earlier review in this session.")
            && sixth.contains("## Task\nBuild it.")
            && sixth.contains("+first")
            && sixth.contains("Draft commit message."),
        "{sixth}"
    );
    assert!(
        !fs::read_to_string(&build_record)
            .unwrap()
            .contains("digest:")
    );
}

/// A pending diff over the inline limit omits the diff from the live prompt,
/// tells the reviewer to inspect the checkout directly, creates no `patch-*`
/// directory while running, and accepts the reviewer's answer without any token
/// prefix, while `--prompt` still includes the diff inline (brief 145).
#[cfg(debug_assertions)]
#[test]
fn large_pending_diff_directs_reviewer_to_checkout_without_spilling() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    let reviews = a.home().join(".local/state/board/reviews/proj");
    // Fail if any `patch-*` directory exists while the fake reviewer is running.
    executable(
        &bin.join("claude"),
        &format!(
            "{}\
             if [ -d \"{reviews}\" ]; then\n\
             \x20   for entry in \"{reviews}\"/patch-*; do\n\
             \x20       [ -e \"$entry\" ] && exit 91\n\
             \x20   done\n\
             fi\n\
             printf '{{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"%s by claude\\\\n\"}}\\n' \"$answer\"\n",
            recording("--resume"),
            reviews = reviews.display(),
        ),
    );
    a.write(
        "agents.md",
        "rev claude m low deep r review\nbuilder codex m - fast b work\n",
    );
    brief(&a, 1, "builder: builder\nrun: r1\n");
    let mut content = "large diff padding line\n".repeat(10);
    content.push_str("DISTINCTIVE_PENDING_DIFF_LINE\n");
    fs::write(a.proj().join("pending"), &content).unwrap();

    let run = |args: &[&str]| {
        let out = a
            .command()
            .env("PATH", &bin)
            .env("BOARD_TEST_REVIEW_INLINE_BYTES", "100")
            .current_dir(a.proj())
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .unwrap();
        (
            out.status.code().unwrap(),
            String::from_utf8(out.stdout).unwrap(),
            String::from_utf8(out.stderr).unwrap(),
        )
    };

    // `--prompt` still inlines the full diff.
    let (code, preview, stderr) = run(&["review", "1", "--prompt"]);
    assert_eq!(code, 0, "{stderr}");
    assert!(
        preview.contains("+DISTINCTIVE_PENDING_DIFF_LINE"),
        "{preview}"
    );
    assert!(!preview.contains("is not inlined"), "{preview}");
    assert_eq!(calls(&bin, "claude"), 0);

    // Live review omits the diff, gives checkout instructions, writes no
    // `patch-*` dir while running, and accepts a plain answer without a token.
    assert_eq!(run(&["review", "1"]), answered("claude", "fresh", ""));
    let live = prompt(&bin, "claude", 1);
    for expected in [
        "bytes) and is not inlined.",
        "git diff --cached HEAD",
        "`git diff`",
        "unignored untracked files from `git status`",
    ] {
        assert!(live.contains(expected), "missing {expected} in {live}");
    }
    assert!(!live.contains("DISTINCTIVE_PENDING_DIFF_LINE"), "{live}");
    assert!(
        !reviews.exists()
            || fs::read_dir(&reviews).unwrap().all(|entry| {
                !entry
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .starts_with("patch-")
            })
    );
}
