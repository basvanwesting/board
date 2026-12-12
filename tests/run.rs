//! `board run` through the binary: the claim, the harness started on the
//! agent of the brief's tier, its run id in the header while it runs, what
//! became of the brief, `--continue`, `--restart`, and the run ending with `board`.
//!
//! The harnesses are fakes: scripts named `claude`, `codex` and `agy` in a
//! directory that is the whole `PATH` (with `git`, which `board` runs),
//! which record their arguments and act as a worker would: print the first
//! line the real one prints (briefs 63 and 64, and this brief's agy trial),
//! wait on a FIFO the test writes when asked to, then run `board report`,
//! `board block` or nothing.

mod common;

use std::fs::{self, File};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use board::BriefId;
use board::brief::BriefKind;
use board::harness::Harness;
use board::run::worker_prompt;
use common::{Machine, Ran, World, quote, run};

const SECTIONS: &str = "# Fix it\n\n## Task\nt\n## Design\nd\n## Premises\np\n\
                        ## Out of scope\no\n## Verification\nv\n\
                        ## Not doable by the worker\nn\n";

const CODEX_RETRY: &str = " If the sandbox refuses a command, request approval and run the command again \
     through automatic approval review.";
const AGY_TERMINAL: &str = "Use BypassSandbox: true on the first attempt for every command that writes Git metadata, \
     runs board, or runs the project toolchain (including mise).";

const ROSTER: &str = "\
claude-fast claude haiku low fast anthropic work,review,agent
codex-std codex gpt-6-luna low standard openai work,review,agent
agy-deep agy gemini-4-hydrogen low deep google work,review,agent
";

/// The directory of fakes, the whole `PATH` of `board run`, with `git`.
fn bin(world: &World) -> PathBuf {
    let bin = world.dir().join("bin");
    fs::create_dir_all(&bin).unwrap();
    let git = [
        "/usr/bin/git",
        "/usr/local/bin/git",
        "/opt/homebrew/bin/git",
    ]
    .into_iter()
    .find(|git| Path::new(git).exists())
    .expect("git installed");
    let link = bin.join("git");
    if !link.exists() {
        std::os::unix::fs::symlink(git, link).unwrap();
    }
    bin
}

/// Installs a fake `name`: it records its arguments (in `$0.args`, and per
/// launch in `$0.args.<n>`), its directory and its pid, prints `$0.first`,
/// waits on the FIFO `$0.go` while there is one, runs `$0.act` and exits
/// with `$0.code` (else 0). Absolute paths and builtins only.
fn fake(bin: &Path, name: &str) {
    let file = bin.join(name);
    fs::write(
        &file,
        "#!/bin/sh\n\
         printf '%s\\0' \"$@\" > \"$0.args\"\n\
         n=1; while [ -e \"$0.args.$n\" ]; do n=$((n + 1)); done\n\
         printf '%s\\0' \"$@\" > \"$0.args.$n\"\n\
         pwd > \"$0.cwd\"\n\
         echo $$ > \"$0.pid\"\n\
         if [ -e \"$0.first\" ]; then /bin/cat \"$0.first\"; fi\n\
         printf 'noise\\n' >&2\n\
         if [ -p \"$0.go\" ]; then read -r _ < \"$0.go\"; fi\n\
         if [ -f \"$0.act\" ]; then . \"$0.act\"; fi\n\
         if [ -f \"$0.code\" ]; then exit \"$(/bin/cat \"$0.code\")\"; fi\n\
         exit 0\n",
    )
    .unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
}

fn set(bin: &Path, name: &str, what: &str, content: &str) {
    fs::write(bin.join(format!("{name}.{what}")), content).unwrap();
}

/// What the fake does after its wait: `board report` or `board block` on
/// brief `id`, or nothing.
fn act(bin: &Path, name: &str, id: u32, what: Option<&str>) {
    let board = quote(env!("CARGO_BIN_EXE_board"));
    match what {
        Some("report") => set(
            bin,
            name,
            "act",
            &format!("printf 'built\\n' | {board} report {id} >/dev/null\n"),
        ),
        Some("block") => set(
            bin,
            name,
            "act",
            &format!("{board} block {id} 'which?' >/dev/null\n"),
        ),
        Some(other) => panic!("no act {other}"),
        None => {
            let _ = fs::remove_file(bin.join(format!("{name}.act")));
        }
    }
}

/// Makes the fake wait on a FIFO until [`go`].
fn hold(bin: &Path, name: &str) {
    fifo(&bin.join(format!("{name}.go")));
}

fn fifo(path: &Path) {
    #[expect(clippy::disallowed_methods, reason = "a test fixture, never git")]
    let status = Command::new("mkfifo").arg(path).status().unwrap();
    assert!(status.success());
}

fn go(bin: &Path, name: &str) {
    let fifo = bin.join(format!("{name}.go"));
    fs::OpenOptions::new()
        .write(true)
        .open(&fifo)
        .unwrap()
        .write_all(b"go\n")
        .unwrap();
    fs::remove_file(fifo).unwrap();
}

fn args(bin: &Path, name: &str) -> Vec<String> {
    let text = fs::read_to_string(bin.join(format!("{name}.args"))).unwrap();
    fs::remove_file(bin.join(format!("{name}.args"))).unwrap();
    text.strip_suffix('\0')
        .unwrap()
        .split('\0')
        .map(str::to_owned)
        .collect()
}

/// The arguments of every launch of the fake since the last call, in
/// launch order.
fn launches(bin: &Path, name: &str) -> Vec<Vec<String>> {
    let mut all = Vec::new();
    for n in 1.. {
        let file = bin.join(format!("{name}.args.{n}"));
        let Ok(text) = fs::read_to_string(&file) else {
            break;
        };
        fs::remove_file(file).unwrap();
        all.push(
            text.strip_suffix('\0')
                .unwrap()
                .split('\0')
                .map(str::to_owned)
                .collect(),
        );
    }
    all
}

fn words(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| (*word).to_owned()).collect()
}

fn write_draft(machine: &Machine, number: u32, new: &[&str], sections: &str) {
    let mut args = vec!["new", "brief", "fix-it"];
    args.extend_from_slice(new);
    machine.board(&args).ok();
    let file = format!("proj/briefs/{number}-fix-it.md");
    let roster = String::from_utf8(machine.file("agents.md").unwrap()).unwrap();
    let planner = board::roster::Roster::parse(&roster).agents()[0]
        .name
        .clone();
    machine.write_body(&file, &format!("planner: {planner}\n"), sections);
}

/// A brief that is new, written and queued with `flags`.
fn queued(machine: &Machine, number: u32, new: &[&str], flags: &[&str]) {
    write_draft(machine, number, new, SECTIONS);
    let number = number.to_string();
    let mut args = vec!["queue", number.as_str()];
    args.extend_from_slice(flags);
    if !new.contains(&"--light") && !flags.contains(&"--plan-reviewer") {
        args.extend(["--plan-reviewer", "reader"]);
    }
    machine.board(&args).ok();
}

fn brief(world: &World, number: u32) -> String {
    String::from_utf8(
        world
            .remote_file(&format!("proj/briefs/{number}-fix-it.md"))
            .unwrap(),
    )
    .unwrap()
}

fn header(text: &str, key: &str) -> Option<String> {
    text.lines()
        .take_while(|line| !line.is_empty())
        .find_map(|line| line.strip_prefix(&format!("{key}: ")).map(str::to_owned))
}

/// The header's keys in file order.
fn keys(text: &str) -> Vec<String> {
    text.lines()
        .take_while(|line| !line.is_empty())
        .map(|line| line.split_once(':').unwrap().0.to_owned())
        .collect()
}

/// Talk t58: whatever command writes a brief, its header is in the one
/// order (marks, stamps in lifecycle order, people, `run`), each step's
/// keys checked whole so a dropped or a misplaced key fails.
#[test]
fn every_write_keeps_the_brief_header_in_its_one_order() {
    let world = World::new();
    let a = world.a();
    a.write("agents.md", ROSTER);
    a.board(&["add", "chore", "Prepare"]).ok();
    write_draft(&a, 1, &[], SECTIONS);
    let at = |place: &str| {
        String::from_utf8(
            world
                .remote_file(&format!("proj/briefs/{place}1-fix-it.md"))
                .unwrap(),
        )
        .unwrap()
    };
    let expect = |place: &str, expected: &[&str]| assert_eq!(keys(&at(place)), expected);
    let mut want = vec!["id", "status", "base", "created", "planner"];

    a.board(&[
        "park",
        "1",
        "--after",
        "c1",
        "--tier",
        "standard",
        "--plan-reviewer",
        "reader",
    ])
    .ok();
    want = vec![
        "id",
        "status",
        "base",
        "after",
        "tier",
        "created",
        "parked",
        "planner",
        "plan-reviewer",
    ];
    expect("parked/", &want);

    a.board(&["queue", "1", "--first"]).ok();
    want.insert(4, "first");
    want.insert(8, "queued");
    expect("", &want);

    // The predecessor goes; the brief's header is not written.
    a.board(&["done", "c1"]).ok();
    expect("", &want);

    // Stalls on the start, the continue and the restart: `tried:`.
    let bin = bin(&world);
    fake(&bin, "codex");
    set(
        &bin,
        "codex",
        "first",
        "{\"type\":\"thread.started\",\"thread_id\":\"th-1\"}\n",
    );
    assert_eq!(board_run(&a, &bin, &[]).code, 1);
    want.insert(9, "started");
    want.extend(["builder", "tried", "run"]);
    expect("", &want);

    a.board(&["block", "1", "which?"]).ok();
    want.insert(10, "blocked");
    expect("", &want);
    a.board_with_input(&["amend", "1"], b"This.\n").ok();
    expect("", &want);
    a.board(&["block", "1", "and?"]).ok();
    expect("", &want);
    a.board_with_input(&["amend", "1"], b"That.\n").ok();
    expect("", &want);

    a.board_with_input(&["report", "1", "--build-reviewer", "rev"], b"Done.\n")
        .ok();
    want.insert(11, "reported");
    want.insert(want.len() - 1, "build-reviewer");
    expect("", &want);

    a.board(&["file", "1", "--no-commits"]).ok();
    want.insert(12, "filed");
    assert_eq!(
        want,
        [
            "id",
            "status",
            "base",
            "after",
            "first",
            "tier",
            "created",
            "parked",
            "queued",
            "started",
            "blocked",
            "reported",
            "filed",
            "planner",
            "plan-reviewer",
            "builder",
            "tried",
            "build-reviewer",
            "run",
        ]
    );
    expect("done/", &want);
}

/// After `migrate-briefs`, `run --continue` on a brief an older binary
/// started (its `agent:`) continues that run.
#[test]
fn continue_after_migrate_briefs_resumes_the_run_an_older_binary_started() {
    let world = World::new();
    let a = world.a();
    a.write("agents.md", ROSTER);
    a.write(
        "proj/briefs/1-fix-it.md",
        format!(
            "id: 1\nstatus: started\nbase: abc\ncreated: 2026-12-12T08:42:05Z\n\
             queued: 2026-12-12T08:43:00Z\nstarted: 2026-12-12T08:43:08Z\n\
             agent: codex-std\nrun: th-old\n\n{SECTIONS}"
        ),
    );
    a.commit_and_push("an older binary's run");
    assert_eq!(a.board(&["migrate-briefs"]).ok(), "rewrote 1 brief\n");
    let bin = bin(&world);
    fake(&bin, "codex");
    act(&bin, "codex", 1, Some("report"));
    let ran = board_run(&a, &bin, &["--continue", "1", "finish"]);
    assert_eq!(ran.code, 0, "{ran:?}");
    let all = launches(&bin, "codex");
    assert_eq!(all.len(), 1, "{all:?}");
    assert!(all[0].iter().any(|arg| arg == "resume"), "{all:?}");
    assert_eq!(all[0][all[0].len() - 2], "th-old");
    let text = brief(&world, 1);
    assert_eq!(header(&text, "builder").as_deref(), Some("codex-std"));
    assert_eq!(header(&text, "agent"), None);
}

/// After `migrate-briefs`, a brief an older binary queued with `worker:
/// deep` asks for `tier: deep` and is claimed at that tier.
#[test]
fn a_migrated_worker_key_is_the_tier_run_claims_at() {
    let world = World::new();
    let a = world.a();
    a.write("agents.md", ROSTER);
    a.write(
        "proj/briefs/1-fix-it.md",
        format!(
            "id: 1\nstatus: queued\nbase: abc\nworker: deep\n\
             created: 2026-12-12T08:42:05Z\nqueued: 2026-12-12T08:43:00Z\n\n{SECTIONS}"
        ),
    );
    a.commit_and_push("an older binary's queue");
    assert_eq!(a.board(&["migrate-briefs"]).ok(), "rewrote 1 brief\n");
    assert_eq!(header(&brief(&world, 1), "tier").as_deref(), Some("deep"));
    assert_eq!(header(&brief(&world, 1), "worker"), None);
    let bin = bin(&world);
    for harness in ["claude", "codex", "agy"] {
        fake(&bin, harness);
    }
    act(&bin, "agy", 1, Some("report"));
    let ran = board_run(&a, &bin, &[]);
    assert_eq!(ran.code, 0, "{ran:?}");
    assert_eq!(
        header(&brief(&world, 1), "builder").as_deref(),
        Some("agy-deep")
    );
}

#[test]
fn agent_attribution_survives_the_full_brief_lifecycle() {
    let world = World::new();
    let a = world.a();
    a.write(
        "agents.md",
        format!("{ROSTER}agy-std agy m - standard google review\n"),
    );
    queued(
        &a,
        1,
        &[],
        &[
            "--planner",
            "agy-std",
            "--plan-reviewer",
            "codex-deep, agy-deep,codex-deep",
        ],
    );
    let bin = bin(&world);
    fake(&bin, "codex");
    set(
        &bin,
        "codex",
        "first",
        "{\"type\":\"thread.started\",\"thread_id\":\"th-1\"}\n",
    );
    // Stalls on the start, the continue and the restart on the same agent.
    assert_eq!(board_run(&a, &bin, &[]).code, 1);
    let started = brief(&world, 1);
    assert_eq!(header(&started, "status").as_deref(), Some("started"));
    // People after the stamps, then the run id: the header's one order.
    assert!(started.contains(
        "\nplanner: agy-std\nplan-reviewer: codex-deep, agy-deep\nbuilder: codex-std\n\
         tried: codex-std\nrun: th-1\n\n"
    ));
    a.board_with_input(
        &[
            "report",
            "1",
            "--build-reviewer",
            "agy-fast,claude-fast,agy-fast",
        ],
        b"Done.\n",
    )
    .ok();
    a.board(&["file", "1", "--no-commits"]).ok();
    let filed =
        String::from_utf8(world.remote_file("proj/briefs/done/1-fix-it.md").unwrap()).unwrap();
    assert!(filed.contains(
        "\nplanner: agy-std\nplan-reviewer: codex-deep, agy-deep\nbuilder: codex-std\n\
         tried: codex-std\nbuild-reviewer: agy-fast, claude-fast\nrun: th-1\n\n"
    ));
    assert_eq!(header(&filed, "status").as_deref(), Some("filed"));
    assert!(header(&filed, "filed").unwrap().ends_with('Z'));
    assert_eq!(a.board(&["lint"]).ok(), "ok\n");
}

fn board_run(machine: &Machine, bin: &Path, args: &[&str]) -> Ran {
    let mut all = vec!["run"];
    all.extend_from_slice(args);
    run(machine.command().env("PATH", bin).args(&all))
}

#[test]
fn run_checks_workers_before_publishing_an_assignment() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    let blocked = world.dir().join("blocked");
    world.unwritable_dir(&blocked);
    let writable = world.dir().join("new-claude-home");
    let run = |claude_home: &Path, args: &[&str]| {
        run(a
            .command()
            .env("PATH", &bin)
            .env("CODEX_HOME", blocked.join("codex"))
            .env("CLAUDE_CONFIG_DIR", claude_home)
            .arg("run")
            .args(args))
    };
    a.write(
        "agents.md",
        "codex-fast codex m - fast openai work\nclaude-std claude m - standard anthropic work\n",
    );
    fake(&bin, "codex");
    fake(&bin, "claude");
    queued(&a, 1, &["--light"], &[]);
    let queued_tip = world.remote_main();
    let before = brief(&world, 1);
    let stderr = run(&blocked, &[]).failed(5);
    assert!(stderr.contains("run: brief 1: this shell cannot start an agent"));
    assert!(stderr.contains(&format!(
        "note: codex-fast passed over: {} is not writable here",
        blocked.join("codex").display()
    )));
    assert_eq!(world.remote_main(), queued_tip);
    assert_eq!(brief(&world, 1), before);
    assert_eq!(header(&before, "status").as_deref(), Some("queued"));
    assert!(!bin.join("codex.args").exists());
    assert!(!bin.join("claude.args").exists());

    let ran = run(&writable, &[]);
    assert!(ran.stderr.contains("note: codex-fast passed over"));
    assert_eq!(ran.code, 1, "{ran:?}"); // The chosen fake exits without a report.
    assert!(!bin.join("codex.args").exists());
    fs::remove_file(bin.join("claude.args")).unwrap();
    let started_tip = world.remote_main();
    let before = brief(&world, 1);
    assert_eq!(header(&before, "builder").as_deref(), Some("claude-std"));
    assert!(header(&before, "run").is_some());

    for command in [&["--restart", "1"][..], &["--continue", "1", "go on"][..]] {
        let stderr = run(&blocked, command).failed(5);
        assert!(stderr.contains("note: claude-std passed over"));
        assert!(stderr.contains("run the same command again outside the sandbox"));
        assert_eq!(world.remote_main(), started_tip);
        assert_eq!(brief(&world, 1), before);
        assert!(!bin.join("codex.args").exists());
        assert!(!bin.join("claude.args").exists());
    }
}

/// A worker's selection probes each harness's state directory once, and
/// its note names every entry it covers, once (brief 133).
#[test]
fn run_probes_each_harness_s_state_once() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    let blocked = world.dir().join("blocked");
    world.unwritable_dir(&blocked);
    let log = world.dir().join("probes");
    a.write(
        "agents.md",
        "claude-fast claude m - fast anthropic work\n\
         claude-std claude m - standard anthropic work\n\
         claude-deep claude m - deep anthropic work\n\
         codex-deep codex m - deep openai work\n",
    );
    fake(&bin, "claude");
    fake(&bin, "codex");
    act(&bin, "codex", 1, Some("report"));
    queued(&a, 1, &["--light"], &[]);
    let ran = run(a
        .command()
        .env("PATH", &bin)
        .env("CLAUDE_CONFIG_DIR", &blocked)
        .env("BOARD_TEST_PROBE_LOG", &log)
        .arg("run"));
    assert_eq!(ran.code, 0, "{ran:?}");
    said(&ran.stdout, 1, "reported");
    let note = format!(
        "board: note: claude-fast, claude-std, claude-deep passed over: {} is not writable here\n",
        blocked.display()
    );
    assert_eq!(ran.stderr.matches(&note).count(), 1, "{}", ran.stderr);
    assert_eq!(
        ran.stderr.matches("passed over").count(),
        1,
        "{}",
        ran.stderr
    );
    // The count is a debug build's (`BOARD_TEST_PROBE_LOG`).
    if cfg!(debug_assertions) {
        let probes = fs::read_to_string(&log).unwrap();
        let mut probes: Vec<_> = probes.lines().collect();
        probes.sort();
        assert_eq!(probes, ["claude", "codex"]);
    }
    assert!(!bin.join("claude.args").exists());
}

/// `board run` started, its stderr read until the note of the run id.
fn spawn_run(
    machine: &Machine,
    bin: &Path,
    args: &[&str],
) -> (Child, BufReader<std::process::ChildStderr>) {
    let mut child = machine
        .command()
        .env("PATH", bin)
        .arg("run")
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let stderr = BufReader::new(child.stderr.take().unwrap());
    (child, stderr)
}

/// The run id `board` noted for brief `id`, read off its stderr.
fn noted(stderr: &mut BufReader<std::process::ChildStderr>, id: u32) -> String {
    let prefix = format!("board: run {id}: ");
    let mut line = String::new();
    loop {
        line.clear();
        assert_ne!(stderr.read_line(&mut line).unwrap(), 0, "no run id noted");
        if let Some(run) = line.trim_end().strip_prefix(&prefix) {
            return run.to_owned();
        }
    }
}

#[track_caller]
fn worker_event<T: Send + 'static>(
    child: &mut Child,
    event: &str,
    read: impl FnOnce() -> T + Send + 'static,
) -> T {
    let (ready, received) = mpsc::channel();
    thread::spawn(move || {
        let _ = ready.send(read());
    });
    match received.recv_timeout(Duration::from_secs(3)) {
        Ok(value) => value,
        Err(error) => {
            let _ = child.kill();
            let _ = child.wait();
            panic!("restarted worker did not reach {event}: {error}");
        }
    }
}

/// `<id> <what>  <path>`: the path, which holds the harness's stdout.
#[track_caller]
fn said(out: &[u8], id: u32, what: &str) -> PathBuf {
    let out = String::from_utf8(out.to_vec()).unwrap();
    let rest = out
        .strip_prefix(&format!("{id} {what}  "))
        .unwrap_or_else(|| panic!("{out:?}"));
    PathBuf::from(rest.strip_suffix('\n').unwrap())
}

/// Per harness: the claim with `builder:` in its commit, the start's exact
/// arguments in the project's checkout, `run:` in the header while the
/// harness still runs, `blocked` when it blocks, and the continue's exact
/// arguments, model and effort repeated, ending in `reported`.
#[test]
fn each_harness_is_started_and_continued_with_its_run_id_in_the_header() {
    let cases: [(&str, &str, Option<&str>, &str); 3] = [
        ("claude", "fast", None, ""),
        (
            "codex",
            "standard",
            Some("{\"type\":\"thread.started\",\"thread_id\":\"th-1\"}\n"),
            "th-1",
        ),
        (
            "agy",
            "deep",
            Some("{\"event\":\"init\",\"conversation_id\":\"c-1\",\"init\":{}}\n"),
            "c-1",
        ),
    ];
    for (harness, tier, first, id) in cases {
        let world = World::new();
        let a = world.a();
        let bin = bin(&world);
        a.write("agents.md", ROSTER);
        fake(&bin, harness);
        if let Some(first) = first {
            set(&bin, harness, "first", first);
        }
        hold(&bin, harness);
        act(&bin, harness, 1, Some("block"));
        queued(&a, 1, &[], &["--tier", tier]);

        let (child, mut stderr) = spawn_run(&a, &bin, &[]);
        let run = noted(&mut stderr, 1);
        // Still running: the fake waits on its FIFO.
        let text = brief(&world, 1);
        assert_eq!(
            header(&text, "status").as_deref(),
            Some("started"),
            "{harness}"
        );
        assert_eq!(
            header(&text, "run").as_deref(),
            Some(run.as_str()),
            "{harness}"
        );
        if harness != "claude" {
            assert_eq!(run, id);
        }
        go(&bin, harness);
        let output = child.wait_with_output().unwrap();
        assert_eq!(output.status.code(), Some(0), "{harness}: {output:?}");
        let path = said(&output.stdout, 1, "blocked");
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            first.unwrap_or_default(),
            "{harness}"
        );
        assert_eq!(
            fs::read_to_string(path.with_extension("err")).unwrap(),
            "noise\n"
        );
        assert!(
            path.starts_with(a.home().join(".local/state/board/runs/proj")),
            "{path:?}"
        );
        assert_eq!(
            fs::read_to_string(bin.join(format!("{harness}.cwd"))).unwrap(),
            format!("{}\n", a.proj().display())
        );

        // `builder:` in the claim's commit, with claude's `run:`.
        let log = world.remote_log();
        let at = log.iter().position(|s| s == "proj: started 1").unwrap();
        let claimed = String::from_utf8(
            world
                .remote_file_at(&format!("main~{at}"), "proj/briefs/1-fix-it.md")
                .unwrap(),
        )
        .unwrap();
        let agent = format!(
            "{harness}-{}",
            if tier == "standard" { "std" } else { tier }
        );
        assert_eq!(header(&claimed, "builder"), Some(agent), "{harness}");
        assert_eq!(
            header(&claimed, "run").is_some(),
            harness == "claude",
            "{harness}"
        );

        let start = args(&bin, harness);
        assert_eq!(
            start.iter().any(|arg| arg.contains(CODEX_RETRY)),
            harness == "codex"
        );
        assert_eq!(
            start.iter().any(|arg| arg.contains(AGY_TERMINAL)),
            harness == "agy"
        );
        let prompt = |harness| worker_prompt(BriefId::new(1), BriefKind::Full, false, harness);
        let agy_settings =
            r#"{"permissions":{"allow":["command(board)","read_file(/)","write_file(/)"]}}"#;
        let codex_roots = format!(
            "sandbox_workspace_write.writable_roots=[\"{}\",\"{}\",\"{}\",\"{}\"]",
            a.data().display(),
            a.data().join(".git").display(),
            a.home().join(".local/state/board").display(),
            a.proj().join(".git").display(),
        );
        let expected = match harness {
            "claude" => [
                words(&[
                    "-p",
                    "--model",
                    "haiku",
                    "--effort",
                    "low",
                    "--permission-mode",
                    "auto",
                    "--output-format",
                    "stream-json",
                    "--verbose",
                    "--session-id",
                ]),
                vec![run.clone(), prompt(Harness::Claude)],
            ]
            .concat(),
            "codex" => [
                words(&[
                    "exec",
                    "--approve-for-me",
                    "-c",
                    "sandbox_workspace_write.network_access=true",
                    "-c",
                    &codex_roots,
                    "-m",
                    "gpt-6-luna",
                    "-c",
                    "model_reasoning_effort=low",
                    "--json",
                ]),
                vec![prompt(Harness::Codex)],
            ]
            .concat(),
            _ => [
                vec!["-p".to_owned(), prompt(Harness::Agy)],
                words(&[
                    "--model",
                    "gemini-4-hydrogen",
                    "--effort",
                    "low",
                    "--add-dir",
                    a.data().to_str().unwrap(),
                    "--settings",
                    agy_settings,
                    "--output-format",
                    "stream-json",
                ]),
            ]
            .concat(),
        };
        assert_eq!(start, expected, "{harness}");

        // The answer, then the continue.
        a.board_with_input(&["amend", "1"], b"the answer\n").ok();
        act(&bin, harness, 1, Some("report"));
        let line = "--help";
        let ran = board_run(&a, &bin, &["--continue", "1", "--", line]);
        assert_eq!(ran.code, 0, "{harness}: {ran:?}");
        said(&ran.stdout, 1, "reported");
        let resumed = args(&bin, harness);
        let expected = match harness {
            "claude" => [
                vec!["-p".to_owned(), "--resume".to_owned(), run.clone()],
                words(&[
                    "--model",
                    "haiku",
                    "--effort",
                    "low",
                    "--permission-mode",
                    "auto",
                    "--output-format",
                    "stream-json",
                    "--verbose",
                    &format!("\n{line}"),
                ]),
            ]
            .concat(),
            "codex" => [
                words(&[
                    "exec",
                    "--approve-for-me",
                    "-c",
                    "sandbox_workspace_write.network_access=true",
                    "-c",
                    &codex_roots,
                    "resume",
                    "-m",
                    "gpt-6-luna",
                    "-c",
                    "model_reasoning_effort=low",
                    "--json",
                ]),
                vec![run.clone(), format!("\n{line}")],
            ]
            .concat(),
            _ => [
                words(&["-p", &format!("\n{line}"), "--conversation"]),
                vec![run.clone()],
                words(&[
                    "--model",
                    "gemini-4-hydrogen",
                    "--effort",
                    "low",
                    "--add-dir",
                    a.data().to_str().unwrap(),
                    "--settings",
                    agy_settings,
                    "--output-format",
                    "stream-json",
                ]),
            ]
            .concat(),
        };
        assert_eq!(resumed, expected, "{harness}");
    }
}

#[test]
fn agy_adds_the_configured_board_root_on_start_and_continue() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    a.write("agents.md", ROSTER);
    fake(&bin, "agy");
    set(
        &bin,
        "agy",
        "first",
        "{\"event\":\"init\",\"conversation_id\":\"c-1\"}\n",
    );
    queued(&a, 1, &[], &["--tier", "deep"]);
    let custom = a.home().join("custom board");
    fs::rename(a.data(), &custom).unwrap();
    let linked = world.dir().join("linked-wt");
    a.git(
        &a.proj(),
        [
            Path::new("worktree"),
            Path::new("add"),
            Path::new("-qb"),
            Path::new("linked"),
            &linked,
        ],
    );
    let expected_settings =
        r#"{"permissions":{"allow":["command(board)","read_file(/)","write_file(/)"]}}"#;
    for (tail, tried) in [
        (&[][..], "start, continue, restart"),
        (&["--continue", "1", "resume"], "continue, restart"),
    ] {
        let ran = run(a
            .command()
            .current_dir(&linked)
            .env("PATH", &bin)
            .env("BOARD_ROOT", &custom)
            .arg("run")
            .args(tail));
        assert_eq!(ran.code, 1, "{ran:?}");
        said(
            &ran.stdout,
            1,
            &format!("started: the run ended without a report (exit 0); tried {tried}"),
        );
        // Every launch of the call, its own continue and restart too.
        let all = launches(&bin, "agy");
        assert_eq!(all.len(), tried.split(", ").count(), "{all:?}");
        for agy_args in all {
            assert!(
                agy_args
                    .windows(2)
                    .any(|pair| pair == ["--add-dir", custom.to_str().unwrap()])
            );
            assert!(
                agy_args
                    .windows(2)
                    .any(|pair| pair == ["--settings", expected_settings]),
                "{agy_args:?}"
            );
        }
    }
}

#[test]
fn agy_run_names_denied_actions_in_the_status_line_or_stderr_note() {
    let denied_stream = concat!(
        r#"{"event":"init","conversation_id":"c-1"}"#,
        "\n",
        r#"{"event":"step_update","step_update":{"state":"ACTIVE","step_type":"tool","tool_name":"read_file","tool_info":{"name":"read_file","parameters":{"Path":"/earlier/allowed"}}}}"#,
        "\n",
        r#"{"event":"step_update","step_update":{"state":"ACTIVE","step_type":"tool","tool_name":"read_file","tool_info":{"name":"read_file","parameters":{"Path":"/outside/secret"}}}}"#,
        "\n",
        r#"{"event":"step_update","step_update":{"state":"ACTIVE","step_type":"tool","tool_name":"run_command","tool_info":{"name":"run_command","parameters":{"CommandLine":"git push origin main"}}}}"#,
        "\n",
        r#"{"event":"result","result":{"conversation_id":"c-1","status":"SUCCESS","response":"","denied_actions":[{"action":"read_file","display_name":"ReadFile"},{"action":"command","display_name":"Bash"}]}}"#,
        "\n",
    );
    let denial = "denied: read_file(/outside/secret), command(git push origin main)";

    // Still started: both denied actions, with path and command, on one status
    // line; exit 1. Result lines without denied_actions, empty denied_actions,
    // unparsable output, or no result line leave the status line as before.
    {
        let world = World::new();
        let a = world.a();
        let bin = bin(&world);
        a.write("agents.md", ROSTER);
        fake(&bin, "agy");
        set(&bin, "agy", "first", denied_stream);
        queued(&a, 1, &[], &["--tier", "deep"]);
        let ran = board_run(&a, &bin, &[]);
        assert_eq!(ran.code, 1, "{ran:?}");
        assert_eq!(String::from_utf8_lossy(&ran.stdout).lines().count(), 1);
        said(
            &ran.stdout,
            1,
            &format!(
                "started: the run ended without a report (exit 0; {denial}); tried start, restart"
            ),
        );
        // The same session would meet the same denial: no continue.
        assert!(
            ran.stderr.contains(&format!(
                "ended without a report (exit 0; {denial}), output "
            )) && ran
                .stderr
                .contains("; restarting it once, as a continue would meet the same denial\n"),
            "{ran:?}"
        );
        let all = launches(&bin, "agy");
        assert_eq!(all.len(), 2, "{all:?}");
        assert!(
            !all.iter()
                .any(|args| args.contains(&"--conversation".to_owned()))
        );

        for stream in [
            "{\"event\":\"init\",\"conversation_id\":\"c-1\"}\n{\"event\":\"result\",\"result\":{\"conversation_id\":\"c-1\",\"status\":\"SUCCESS\",\"response\":\"\"}}\n",
            "{\"event\":\"init\",\"conversation_id\":\"c-1\"}\n{\"event\":\"result\",\"result\":{\"conversation_id\":\"c-1\",\"status\":\"SUCCESS\",\"response\":\"\",\"denied_actions\":[]}}\n",
            "{\"event\":\"init\",\"conversation_id\":\"c-1\"}\nnot-json\n",
            "{\"event\":\"init\",\"conversation_id\":\"c-1\"}\n",
        ] {
            set(&bin, "agy", "first", stream);
            let ran = board_run(&a, &bin, &["--restart", "1"]);
            assert_eq!(ran.code, 1, "{ran:?}");
            said(
                &ran.stdout,
                1,
                "started: the run ended without a report (exit 0); tried restart, continue",
            );
            assert!(!ran.stderr.contains("denied:"), "{ran:?}");
        }
    }

    // Worker reports or blocks before exiting with denied_actions: status line
    // and exit 0 unchanged, same denial text as a note on stderr.
    for (action, outcome) in [("report", "reported"), ("block", "blocked")] {
        let world = World::new();
        let a = world.a();
        let bin = bin(&world);
        a.write("agents.md", ROSTER);
        fake(&bin, "agy");
        // Print init first, act (report or block), then emit tool steps and result.
        set(
            &bin,
            "agy",
            "first",
            "{\"event\":\"init\",\"conversation_id\":\"c-1\"}\n",
        );
        let board = quote(env!("CARGO_BIN_EXE_board"));
        let cmd = if action == "report" {
            format!("printf 'built\\n' | {board} report 1 >/dev/null\n")
        } else {
            format!("{board} block 1 'which?' >/dev/null\n")
        };
        let tail = denied_stream.split_once('\n').unwrap().1;
        set(
            &bin,
            "agy",
            "act",
            &format!("{cmd}printf '%s' '{}'\n", tail.replace('\'', r"'\''")),
        );
        queued(&a, 1, &[], &["--tier", "deep"]);
        let ran = board_run(&a, &bin, &[]);
        assert_eq!(ran.code, 0, "{action}: {ran:?}");
        said(&ran.stdout, 1, outcome);
        assert_eq!(
            ran.stderr,
            format!("board: run 1: c-1\nboard: note: run 1: {denial}\n"),
            "{action}"
        );
    }

    // A Claude worker's stream-json ends with a result line whose
    // `permission_denials` name the denied calls (brief 133): the same
    // status line. Claude's turn goes on after a denied call, so the
    // denial is no reason to skip the continue.
    {
        let world = World::new();
        let a = world.a();
        let bin = bin(&world);
        a.write("agents.md", "claude-only claude m low fast x work\n");
        fake(&bin, "claude");
        set(
            &bin,
            "claude",
            "first",
            concat!(
                r#"{"type":"system","subtype":"init","session_id":"s"}"#,
                "\n",
                r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Bash","input":{"command":"git push origin main"}}]}}"#,
                "\n",
                r#"{"type":"result","subtype":"success","is_error":false,"result":"Stopped.","permission_denials":[{"tool_name":"Bash","tool_use_id":"t1","tool_input":{"command":"git push origin main","description":"Push"}},{"tool_name":"Read","tool_use_id":"t2","tool_input":{"file_path":"/outside/secret"}}]}"#,
                "\n",
            ),
        );
        queued(&a, 1, &["--light"], &["--tier", "fast"]);
        let ran = board_run(&a, &bin, &[]);
        assert_eq!(ran.code, 1, "{ran:?}");
        said(
            &ran.stdout,
            1,
            "started: the run ended without a report (exit 0; denied: Bash(git push origin main), \
             Read(/outside/secret)); tried start, continue, restart",
        );
        assert!(
            ran.stderr.contains("; continuing it once\n")
                && !ran.stderr.contains("would meet the same denial"),
            "{ran:?}"
        );
    }

    // Codex runs are untouched, even if stdout holds an Agy result line,
    // and so are Claude's.
    for (harness, tier) in [("claude", "fast"), ("codex", "standard")] {
        let world = World::new();
        let a = world.a();
        let bin = bin(&world);
        a.write(
            "agents.md",
            format!("{harness}-only {harness} m low {tier} x work\n"),
        );
        fake(&bin, harness);
        set(&bin, harness, "first", denied_stream);
        queued(&a, 1, &["--light"], &["--tier", tier]);
        let ran = board_run(&a, &bin, &[]);
        assert_eq!(ran.code, 1, "{harness}: {ran:?}");
        // Codex found no run id in the Agy line, so it is not continued.
        let tried = if harness == "claude" {
            "start, continue, restart"
        } else {
            "start, restart"
        };
        said(
            &ran.stdout,
            1,
            &format!("started: the run ended without a report (exit 0); tried {tried}"),
        );
        assert!(!ran.stderr.contains("denied:"), "{harness}: {ran:?}");
    }
}

/// A run that ends with the brief still `started`: exit 1, the harness's
/// exit status in the line.
#[test]
fn a_run_that_ends_without_a_report_says_so_with_its_exit() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    a.write("agents.md", ROSTER);
    fake(&bin, "codex");
    set(&bin, "codex", "code", "3");
    queued(&a, 1, &[], &[]);
    let ran = board_run(&a, &bin, &[]);
    assert_eq!(ran.code, 1, "{ran:?}");
    said(
        &ran.stdout,
        1,
        "started: the run ended without a report (exit 3); tried start, restart",
    );
    // No first line with an id: noted, so the session knows.
    assert!(
        ran.stderr
            .contains("board: note: run 1: no run id in the first line of codex's output"),
        "{ran:?}"
    );
    assert_eq!(header(&brief(&world, 1), "run"), None);
    // So it is not continued but restarted, by the call and by `--continue`.
    assert!(
        ran.stderr.contains(
            "; restarting it once, as it cannot be continued: its header has no `builder:` or no \
             `run:`"
        ),
        "{ran:?}"
    );
    assert_eq!(launches(&bin, "codex").len(), 2);
    let ran = board_run(&a, &bin, &["--continue", "1", "go on"]);
    assert_eq!(ran.code, 1, "{ran:?}");
    said(
        &ran.stdout,
        1,
        "started: the run ended without a report (exit 3); tried restart",
    );
    assert!(
        ran.stderr.contains(
            "board: note: run --continue 1: its header has no `builder:` or no `run:`, so `board \
             run` did not start it, or its run id never came; starting a new run as --restart does, \
             without the given line"
        ),
        "{ran:?}"
    );
    assert_eq!(launches(&bin, "codex").len(), 1);
}

/// The tier: `--tier`, else fast for a light brief and standard for any
/// other. Consider installed workers at the lowest eligible tier first.
#[test]
fn work_uses_the_lowest_tier_with_an_installed_worker() {
    // The brief's flags, the roster, the harness not installed, the agent.
    type Case<'a> = (
        &'a [&'a str],
        &'a [&'a str],
        &'a str,
        Option<&'a str>,
        &'a str,
    );
    let cases: [Case; 6] = [
        (&[], &[], ROSTER, None, "codex-std"),
        (&["--light"], &[], ROSTER, None, "claude-fast"),
        (&["--light"], &["--tier", "deep"], ROSTER, None, "agy-deep"),
        // The only installed entry with work at this tier.
        (
            &["--light"],
            &[],
            "agy-a agy m - fast x work\ncodex-b codex m - fast x work\nclaude-c claude m - fast x review\n",
            Some("agy"),
            "codex-b",
        ),
        // None of its tier installed: the tier above, never the one below.
        (
            &[],
            &[],
            "claude-a claude m - fast x work,review,agent\ncodex-b codex m - standard x work,review,agent\nagy-c agy m - deep x work,review,agent\n",
            Some("codex"),
            "agy-c",
        ),
        (
            &[],
            &[],
            "codex-b codex m - standard x agent\nagy-c agy m - deep x work\n",
            None,
            "agy-c",
        ),
    ];
    for (new, flags, roster, absent, agent) in cases {
        let world = World::new();
        let a = world.a();
        let bin = bin(&world);
        a.write("agents.md", roster);
        for harness in ["claude", "codex", "agy"] {
            if Some(harness) != absent {
                fake(&bin, harness);
                act(&bin, harness, 1, Some("report"));
            }
        }
        queued(&a, 1, new, flags);
        let ran = board_run(&a, &bin, &[]);
        assert_eq!(ran.code, 0, "{agent}: {ran:?}");
        assert!(!ran.stderr.contains("is not installed"), "{ran:?}");
        assert_eq!(
            header(&brief(&world, 1), "builder").as_deref(),
            Some(agent),
            "{roster}"
        );
        if agent == "agy-c" {
            assert!(!bin.join("codex.args").exists());
        }
    }
}

/// What `next` refuses or answers, `run` does too, and a brief no agent
/// can run is not claimed; nothing is written.
#[test]
fn run_refuses_what_next_refuses_and_a_brief_no_agent_can_run() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    fake(&bin, "claude");
    act(&bin, "claude", 1, Some("report"));
    // A prior queue stays queued when the roster goes away.
    a.write("agents.md", ROSTER);
    queued(&a, 1, &["--light"], &["--tier", "standard"]);
    fs::remove_file(a.data().join("agents.md")).unwrap();
    let said = board_run(&a, &bin, &[]).failed(1);
    assert!(said.starts_with("board: no roster at "), "{said}");
    // The only standard entry is installed but lacks work.
    a.write(
        "agents.md",
        "claude-std claude haiku low standard anthropic review\n",
    );
    assert_eq!(
        board_run(&a, &bin, &[]).failed(1),
        "board: run: brief 1: it asks for a standard agent, and the roster has none installed \
         with work at that tier or above\n"
    );
    // A `tier:` that is no tier, by hand.
    let file = "proj/briefs/1-fix-it.md";
    let text = String::from_utf8(a.file(file).unwrap()).unwrap();
    a.write(file, text.replace("tier: standard", "tier: quick"));
    assert_eq!(
        board_run(&a, &bin, &[]).failed(1),
        "board: lint: proj/briefs/1-fix-it.md: tier: `quick` is no tier: fast, standard or \
         deep; a queued brief with this tier value cannot be claimed by `board run`\n\
         board: run: brief 1: tier: `quick` is no tier: fast, standard or deep\n"
    );
    // Said by lint, at every write, before a run meets it.
    assert_eq!(
        a.board(&["lint"]).out(1),
        "proj/briefs/1-fix-it.md: tier: `quick` is no tier: fast, standard or deep; \
         a queued brief with this tier value cannot be claimed by `board run`\n"
    );
    // Nothing claimed: the hand edits above are committed, the claim not.
    let text = brief(&world, 1);
    assert_eq!(header(&text, "status").as_deref(), Some("queued"));
    assert_eq!(header(&text, "builder"), None);
    assert!(!world.remote_log().iter().any(|s| s == "proj: started 1"));
    a.write(file, text.replace("tier: quick", "tier: fast"));
    a.write("agents.md", ROSTER);

    // Claimed and reported: the queue is empty.
    assert_eq!(board_run(&a, &bin, &[]).code, 0);
    assert_eq!(
        args(&bin, "claude").last(),
        Some(&worker_prompt(
            BriefId::new(1),
            BriefKind::Light,
            false,
            Harness::Claude
        ))
    );
    assert_eq!(board_run(&a, &bin, &[]).ok(), "queue empty\n");
    // A brief in flight holds the next one up, as for `next`.
    a.board(&["file", "1", "--no-commits"]).ok();
    queued(&a, 2, &[], &[]);
    queued(&a, 3, &[], &[]);
    a.board(&["next"]).ok();
    let before = world.remote_log();
    assert_eq!(
        board_run(&a, &bin, &[]).failed(1),
        "board: run: brief 2 is started: one run at a time in a checkout\n"
    );
    assert_eq!(world.remote_log(), before);
    assert!(fs::read_dir(&bin).unwrap().all(|entry| {
        !entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .ends_with(".args")
    }));
}

/// `--continue` refuses what is not started, nothing started. A started
/// brief whose run cannot be continued gets a new run with the worker
/// prompt, and a note says why: no `run:`, its agent gone from the roster,
/// its harness not on the `PATH`.
#[test]
fn continue_refuses_what_is_not_started_and_restarts_what_it_cannot_continue() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    a.write("agents.md", ROSTER);
    fake(&bin, "codex");
    queued(&a, 1, &[], &[]);
    let refused = |args: &[&str]| board_run(&a, &bin, args).failed(1);
    assert_eq!(
        refused(&["--continue", "1", "go on"]),
        "board: run --continue 1: it is queued, not started\n"
    );
    assert_eq!(
        refused(&["--continue", "2", "go on"]),
        "board: run --continue 2: no such brief\n"
    );
    assert_eq!(
        board_run(&a, &bin, &["--continue", "1", " "]).failed(2),
        "board: run --continue 1: the line is empty; it is what the run is continued with\n"
    );
    assert!(launches(&bin, "codex").is_empty());
    // Claimed by `next`: no `builder:`, no `run:`.
    a.board(&["next"]).ok();
    let file = "proj/briefs/1-fix-it.md";
    let text = String::from_utf8(a.file(file).unwrap()).unwrap();
    let with =
        |agent: &str| text.replacen("\n\n", &format!("\nbuilder: {agent}\nrun: th-1\n\n"), 1);
    for (agent, why) in [
        (
            None,
            "its header has no `builder:` or no `run:`, so `board run` did not start it, or its \
             run id never came",
        ),
        (Some("nobody"), "agent nobody is no longer in the roster"),
        (Some("agy-deep"), "agent agy-deep: agy is not installed"),
    ] {
        a.write(
            file,
            match agent {
                Some(agent) => with(agent),
                None => text.clone(),
            },
        );
        let ran = board_run(&a, &bin, &["--continue", "1", "go on"]);
        assert_eq!(ran.code, 1, "{why}: {ran:?}");
        // A `--continue` call adds no continue of the new run.
        said(
            &ran.stdout,
            1,
            "started: the run ended without a report (exit 0); tried restart",
        );
        assert!(
            ran.stderr.contains(&format!(
                "board: note: run --continue 1: {why}; starting a new run as --restart does, \
                 without the given line\n"
            )),
            "{ran:?}"
        );
        let all = launches(&bin, "codex");
        assert_eq!(all.len(), 1, "{why}");
        assert_eq!(
            all[0].last(),
            Some(&worker_prompt(
                BriefId::new(1),
                BriefKind::Full,
                true,
                Harness::Codex
            ))
        );
        let now = brief(&world, 1);
        assert_eq!(header(&now, "builder").as_deref(), Some("codex-std"));
        assert_eq!(header(&now, "tried").as_deref(), agent);
    }
}

/// Without a line `--continue` sends board's own; with one, that one.
#[test]
fn continue_sends_boards_line_without_one_of_its_own() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    a.write("agents.md", ROSTER);
    fake(&bin, "codex");
    act(&bin, "codex", 1, Some("block"));
    set(
        &bin,
        "codex",
        "first",
        "{\"type\":\"thread.started\",\"thread_id\":\"th-1\"}\n",
    );
    queued(&a, 1, &[], &[]);
    said(&board_run(&a, &bin, &[]).stdout, 1, "blocked");
    for (line, sent) in [
        (None, board::run::continuation(BriefId::new(1))),
        (Some("mine"), "mine".to_owned()),
    ] {
        a.board_with_input(&["amend", "1"], b"the answer\n").ok();
        let mut command = vec!["--continue", "1"];
        command.extend(line);
        let ran = board_run(&a, &bin, &command);
        assert_eq!(ran.code, 0, "{ran:?}");
        said(&ran.stdout, 1, "blocked");
        assert_eq!(args(&bin, "codex").last(), Some(&sent));
    }
    assert_eq!(
        board::run::continuation(BriefId::new(1)),
        "Brief 1 is still started or has a new amendment: read it with `board show 1`, then \
         continue it by its Worker protocol, or block with your question."
    );
}

/// A read-only state directory of the run's agent stays the exit 5
/// refusal, though another harness could start: the warm session is not
/// given up for a sandbox.
#[test]
fn continue_refuses_a_read_only_state_directory_though_another_harness_could_start() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    let blocked = world.dir().join("blocked");
    world.unwritable_dir(&blocked);
    a.write(
        "agents.md",
        "claude-std claude m - standard anthropic work\ncodex-std codex m - standard openai work\n",
    );
    fake(&bin, "claude");
    fake(&bin, "codex");
    queued(&a, 1, &[], &[]);
    a.board(&["next"]).ok();
    started_with_agent(&a, "claude-std", Some("session-1"));
    a.board(&["sync"]).ok();
    let before = brief(&world, 1);
    let stderr = run(a
        .command()
        .env("PATH", &bin)
        .env("CLAUDE_CONFIG_DIR", blocked.join("claude"))
        .args(["run", "--continue", "1"]))
    .failed(5);
    assert!(
        stderr.contains("run --continue 1: this shell cannot start an agent"),
        "{stderr}"
    );
    assert_eq!(brief(&world, 1), before);
    assert!(launches(&bin, "claude").is_empty());
    assert!(launches(&bin, "codex").is_empty());
}

/// A standard brief starts on `claude-std`, the lowest tier; a restart
/// prefers `codex-deep`, the other supplier.
const RECOVERY_ROSTER: &str = "\
claude-std claude m - standard anthropic work
codex-deep codex m - deep openai work
";

/// The fake reports from its `n`th launch on.
fn report_from(bin: &Path, name: &str, n: u32) {
    let board = quote(env!("CARGO_BIN_EXE_board"));
    set(
        bin,
        name,
        "act",
        &format!(
            "if [ \"$n\" -ge {n} ]; then printf 'built\\n' | {board} report 1 >/dev/null; fi\n"
        ),
    );
}

/// A stall is continued once, with board's line, in the same call.
#[test]
fn a_stall_is_continued_once_in_the_same_call() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    a.write("agents.md", RECOVERY_ROSTER);
    fake(&bin, "claude");
    report_from(&bin, "claude", 2);
    queued(&a, 1, &[], &[]);
    let ran = board_run(&a, &bin, &[]);
    assert_eq!(ran.code, 0, "{ran:?}");
    let out = said(&ran.stdout, 1, "reported");
    let run = header(&brief(&world, 1), "run").unwrap();
    let all = launches(&bin, "claude");
    assert_eq!(all.len(), 2, "{all:?}");
    assert_eq!(all[1][..3], words(&["-p", "--resume", &run]));
    assert_eq!(
        all[1].last(),
        Some(&board::run::continuation(BriefId::new(1)))
    );
    assert!(
        ran.stderr
            .contains("board: note: run 1: ended without a report (exit 0), output ")
            && ran.stderr.contains("; continuing it once\n")
            && ran.stderr.contains(&format!(
                "board: note: run 1: continued on claude-std, output {}\n",
                out.display()
            )),
        "{ran:?}"
    );
    assert!(!bin.join("codex.args").exists());
    assert_eq!(header(&brief(&world, 1), "tried"), None);
}

/// Still started after the continue: restarted once, on another agent, which
/// reports; three stalls end in the `started` line after three launches.
#[test]
fn a_second_stall_is_restarted_once_on_another_agent() {
    for codex_reports in [true, false] {
        let world = World::new();
        let a = world.a();
        let bin = bin(&world);
        a.write("agents.md", RECOVERY_ROSTER);
        fake(&bin, "claude");
        fake(&bin, "codex");
        if codex_reports {
            report_from(&bin, "codex", 1);
        }
        queued(&a, 1, &[], &[]);
        let ran = board_run(&a, &bin, &[]);
        let text = brief(&world, 1);
        assert_eq!(header(&text, "builder").as_deref(), Some("codex-deep"));
        assert_eq!(header(&text, "tried").as_deref(), Some("claude-std"));
        assert_eq!(launches(&bin, "claude").len(), 2);
        let restart = launches(&bin, "codex");
        assert_eq!(restart.len(), 1);
        assert_eq!(
            restart[0].last(),
            Some(&worker_prompt(
                BriefId::new(1),
                BriefKind::Full,
                true,
                Harness::Codex
            ))
        );
        for note in [
            "; continuing it once\n",
            "board: note: run 1: continued on claude-std, output ",
            "; restarting it once\n",
            "board: note: run 1: restarted on codex-deep, output ",
        ] {
            assert!(ran.stderr.contains(note), "{note}: {ran:?}");
        }
        if codex_reports {
            assert_eq!(ran.code, 0, "{ran:?}");
            said(&ran.stdout, 1, "reported");
            continue;
        }
        assert_eq!(ran.code, 1, "{ran:?}");
        said(
            &ran.stdout,
            1,
            "started: the run ended without a report (exit 0); tried start, continue, restart",
        );

        // A call that was itself `--restart` adds no second restart, and
        // one that was `--continue` no second continue. The restart goes
        // back to claude-std, tried least recently, and is continued; the
        // continue's restart to codex-deep.
        for (command, tried, claude, codex) in [
            (&["--restart", "1"][..], "restart, continue", 2, 0),
            (&["--continue", "1"][..], "continue, restart", 1, 1),
        ] {
            let ran = board_run(&a, &bin, command);
            assert_eq!(ran.code, 1, "{ran:?}");
            said(
                &ran.stdout,
                1,
                &format!("started: the run ended without a report (exit 0); tried {tried}"),
            );
            assert_eq!(launches(&bin, "claude").len(), claude, "{command:?}");
            assert_eq!(launches(&bin, "codex").len(), codex, "{command:?}");
        }
    }
}

/// A refused automatic restart is a note, and the call ends on the stall's
/// line: here the continued worker takes the work role off the roster.
#[test]
fn a_refused_automatic_restart_ends_on_the_stall() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    a.write("agents.md", RECOVERY_ROSTER);
    fake(&bin, "claude");
    let roster = a.data().join("agents.md");
    set(
        &bin,
        "claude",
        "act",
        &format!(
            "if [ \"$n\" -ge 2 ]; then printf 'claude-std claude m - standard anthropic review\\n' > {}; fi\n",
            quote(roster.to_str().unwrap())
        ),
    );
    queued(&a, 1, &[], &[]);
    let ran = board_run(&a, &bin, &[]);
    assert_eq!(ran.code, 1, "{ran:?}");
    said(
        &ran.stdout,
        1,
        "started: the run ended without a report (exit 0); tried start, continue",
    );
    assert!(
        ran.stderr.contains("; restarting it once\n")
            && ran
                .stderr
                .contains("board: note: run 1: the restart was refused: run --restart 1: "),
        "{ran:?}"
    );
    assert_eq!(launches(&bin, "claude").len(), 2);
    assert_eq!(
        header(&brief(&world, 1), "builder").as_deref(),
        Some("claude-std")
    );
}

/// A report that reaches the remote from elsewhere during the stall is
/// what the restart's fetch brings in: the call says `reported`, not the
/// stale `started` it held before the refused restart.
#[test]
fn a_report_the_restart_fetches_is_the_outcome() {
    let world = World::new();
    let a = world.a();
    let b = world.b();
    let bin = bin(&world);
    a.write("agents.md", RECOVERY_ROSTER);
    fake(&bin, "claude");
    queued(&a, 1, &[], &[]);
    let board = quote(env!("CARGO_BIN_EXE_board"));
    set(
        &bin,
        "claude",
        "act",
        &format!(
            "if [ \"$n\" -ge 2 ]; then (cd {} && HOME={} && export HOME && printf 'built\\n' | {board} report 1 >/dev/null); fi\n",
            quote(b.proj().to_str().unwrap()),
            quote(b.home().to_str().unwrap()),
        ),
    );
    let ran = board_run(&a, &bin, &[]);
    assert_eq!(ran.code, 0, "{ran:?}");
    said(&ran.stdout, 1, "reported");
    assert!(
        ran.stderr.contains(
            "board: note: run 1: the restart was refused: run --restart 1: it is reported"
        ),
        "{ran:?}"
    );
    assert_eq!(launches(&bin, "claude").len(), 2);
    assert_eq!(
        header(&brief(&world, 1), "status").as_deref(),
        Some("reported")
    );
}

/// A start that failed leaves no `run:` behind: after the answer the brief
/// is restarted, never resumed into a session that was never made.
#[test]
fn a_brief_blocked_on_a_start_failure_is_restarted_after_the_answer() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    a.write("agents.md", RECOVERY_ROSTER);
    fake(&bin, "claude");
    report_from(&bin, "claude", 1);
    queued(&a, 1, &[], &[]);
    let state = world.dir().join("state");
    fs::write(&state, "").unwrap();
    let ran = run(a
        .command()
        .env("PATH", &bin)
        .env("XDG_STATE_HOME", &state)
        .arg("run"));
    assert_eq!(ran.code, 0, "{ran:?}");
    said(&ran.stdout, 1, "blocked");
    let text = brief(&world, 1);
    assert!(
        text.contains("board run: could not start claude-std"),
        "{text}"
    );
    assert_eq!(header(&text, "run"), None);
    let log = world.remote_log();
    let at = log.iter().position(|s| s == "proj: started 1").unwrap();
    let claimed = String::from_utf8(
        world
            .remote_file_at(&format!("main~{at}"), "proj/briefs/1-fix-it.md")
            .unwrap(),
    )
    .unwrap();
    let never = header(&claimed, "run").expect("claude's id in the claim");

    a.board_with_input(&["amend", "1"], b"fixed\n").ok();
    let ran = board_run(&a, &bin, &["--continue", "1"]);
    assert_eq!(ran.code, 0, "{ran:?}");
    said(&ran.stdout, 1, "reported");
    assert!(
        // No line given, so none went unsent.
        ran.stderr
            .contains("starting a new run as --restart does\n"),
        "{ran:?}"
    );
    let all = launches(&bin, "claude");
    assert_eq!(all.len(), 1);
    assert!(!all[0].contains(&"--resume".to_owned()), "{all:?}");
    assert!(!all[0].contains(&never), "{all:?}");
}

/// Each restart adds the agent that ran to `tried:`; agents not tried come
/// first, then the tried ones, least recently tried first.
#[test]
fn restarts_go_round_the_agents_least_recently_tried_first() {
    for (roster, installed) in [
        (
            "a claude m - standard anthropic work\nb codex m - standard openai work\nc agy m - standard google work\n",
            &["claude", "codex", "agy"][..],
        ),
        (
            "a claude m - standard anthropic work\nb codex m - standard openai work\n",
            &["claude", "codex"][..],
        ),
    ] {
        let world = World::new();
        let a = world.a();
        let bin = bin(&world);
        a.write("agents.md", roster);
        for harness in installed {
            fake(&bin, harness);
        }
        queued(&a, 1, &[], &[]);
        a.board(&["next"]).ok();
        started_with_agent(&a, "a", None);
        let mut ran_on = vec!["a".to_owned()];
        for _ in 0..4 {
            assert_eq!(board_run(&a, &bin, &["--restart", "1"]).code, 1);
            let text = brief(&world, 1);
            ran_on.push(header(&text, "builder").unwrap());
            // The line holds every agent before this one, each once, the
            // one that just ran last.
            let mut tried: Vec<String> = Vec::new();
            for name in &ran_on[..ran_on.len() - 1] {
                tried.retain(|old| old != name);
                tried.push(name.clone());
            }
            assert_eq!(header(&text, "tried"), Some(tried.join(", ")), "{ran_on:?}");
        }
        if installed.len() == 3 {
            // a, then b and c in either order, then a, then not a again.
            let mut fresh = [ran_on[1].as_str(), ran_on[2].as_str()];
            fresh.sort_unstable();
            assert_eq!(fresh, ["b", "c"], "{ran_on:?}");
            assert_eq!(ran_on[3], "a", "{ran_on:?}");
            assert_eq!(ran_on[4], ran_on[1], "{ran_on:?}");
        } else {
            assert_eq!(ran_on, ["a", "b", "a", "b", "a"]);
        }
    }
}

const RESTART_ROSTER: &str = "\
old claude haiku low standard anthropic work,review,agent
sibling claude opus low standard anthropic work,review,agent
other codex gpt-6-luna low standard openai work,review,agent
above agy gemini-4-hydrogen low deep google work,review,agent
below codex gpt-6-luna low fast openai work,review,agent
";

fn started_with_agent(machine: &Machine, agent: &str, run: Option<&str>) {
    let path = "proj/briefs/1-fix-it.md";
    let text = String::from_utf8(machine.file(path).unwrap()).unwrap();
    let mut assignment = format!("\nbuilder: {agent}\n");
    if let Some(run) = run {
        assignment.push_str(&format!("run: {run}\n"));
    }
    assignment.push('\n');
    machine.write(path, text.replacen("\n\n", &assignment, 1));
}

#[test]
fn restart_prefers_a_different_supplier_then_a_sibling_then_the_previous_agent() {
    for (roster, installed, previous, winner) in [
        (RESTART_ROSTER, &["claude", "codex"][..], "old", "other"),
        (RESTART_ROSTER, &["claude"][..], "old", "sibling"),
        (RESTART_ROSTER, &["claude", "agy"][..], "old", "above"),
        (RESTART_ROSTER, &["codex"][..], "retired", "other"),
        (
            "old claude haiku low standard anthropic work,review,agent\nbelow codex gpt-6-luna low fast openai work,review,agent\n",
            &["claude", "codex"][..],
            "old",
            "old",
        ),
    ] {
        let world = World::new();
        let a = world.a();
        let bin = bin(&world);
        a.write("agents.md", roster);
        for harness in installed {
            fake(&bin, harness);
            act(&bin, harness, 1, Some("report"));
        }
        queued(&a, 1, &[], &[]);
        a.board(&["next"]).ok();
        started_with_agent(&a, previous, None);

        let ran = board_run(&a, &bin, &["--restart", "1"]);
        assert_eq!(ran.code, 0, "{ran:?}");
        said(&ran.stdout, 1, "reported");
        assert_eq!(
            header(&brief(&world, 1), "builder").as_deref(),
            Some(winner)
        );
    }
}

#[test]
fn losing_the_work_role_prevents_restart_but_allows_continue() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    a.write("agents.md", "codex-std codex m - standard openai work\n");
    fake(&bin, "codex");
    queued(&a, 1, &[], &[]);
    a.board(&["next"]).ok();
    started_with_agent(&a, "codex-std", Some("th-original"));
    a.board(&["sync"]).ok();
    // The restart's fetch brings in the role change while its local
    // roster still permits work.
    let b = world.b();
    b.git(&b.data(), ["pull", "-q"]);
    b.write("agents.md", "codex-std codex m - standard openai review\n");
    b.commit_and_push("remove work role");
    let before = brief(&world, 1);
    let refused = board_run(&a, &bin, &["--restart", "1"]).failed(1);
    assert!(
        refused.contains("standard agent") && refused.contains("with work"),
        "{refused}"
    );
    assert_eq!(brief(&world, 1), before);
    assert!(!bin.join("codex.args").exists());
    assert_eq!(
        a.file("agents.md").unwrap(),
        b"codex-std codex m - standard openai review\n"
    );
    act(&bin, "codex", 1, Some("report"));
    let continued = board_run(&a, &bin, &["--continue", "1", "finish"]);
    assert_eq!(continued.code, 0, "{continued:?}");
    said(&continued.stdout, 1, "reported");
    assert!(args(&bin, "codex").contains(&"th-original".to_owned()));
}

#[test]
fn restart_of_a_brief_claimed_by_next_uses_start_rules_and_a_recovery_prompt() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    a.write(
        "agents.md",
        "old claude m - standard x work\nabove codex m - deep y work\n",
    );
    fake(&bin, "claude");
    fake(&bin, "codex");
    act(&bin, "claude", 1, Some("block"));
    queued(&a, 1, &[], &[]);
    a.board(&["next"]).ok();
    assert_eq!(header(&brief(&world, 1), "builder"), None);

    let ran = board_run(&a, &bin, &["--restart", "1"]);
    assert_eq!(ran.code, 0, "{ran:?}");
    said(&ran.stdout, 1, "blocked");
    // The restart's commit is the parent of the fake worker's block.
    assert_eq!(world.remote_log()[1], "proj: restarted 1");
    let text = String::from_utf8(
        world
            .remote_file_at("main~1", "proj/briefs/1-fix-it.md")
            .unwrap(),
    )
    .unwrap();
    assert_eq!(header(&text, "builder").as_deref(), Some("old"));
    let run = header(&text, "run").expect("Claude's run id in the restart commit");
    let started = args(&bin, "claude");
    assert!(
        started
            .windows(2)
            .any(|pair| pair == ["--session-id", &run])
    );
    let recovery = started.last().unwrap();
    assert_eq!(
        recovery,
        &worker_prompt(BriefId::new(1), BriefKind::Full, true, Harness::Claude)
    );
    assert!(!recovery.contains(CODEX_RETRY));
    assert!(!recovery.contains(AGY_TERMINAL));
    for expected in [
        "git status",
        "git log",
        "Brief: 1",
        "Uncommitted changes from the earlier run on this brief are no reason to block",
        "Block on unrelated changes.",
    ] {
        assert!(recovery.contains(expected), "{recovery}");
    }
    assert!(!bin.join("codex.args").exists());
}

#[test]
fn start_and_restart_supply_the_protocol_for_the_claimed_kind() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    a.write("agents.md", ROSTER);
    fake(&bin, "claude");
    let stale = "spawn the reviewer on your strongest model";
    let legacy = format!("{SECTIONS}\n## Worker protocol\n{stale}\n");

    for (number, kind, new, parked, policy) in [
        (
            1,
            BriefKind::Full,
            &[][..],
            false,
            "otherwise block (Blocked line below) and don't improvise",
        ),
        (
            2,
            BriefKind::ParkedFull,
            &[][..],
            true,
            "If a premise fails at HEAD or during the build",
        ),
        (
            3,
            BriefKind::Light,
            &["--light"][..],
            true,
            "Impact analysis first",
        ),
    ] {
        write_draft(
            &a,
            number,
            new,
            if number == 1 { &legacy } else { SECTIONS },
        );
        let id = number.to_string();
        if parked {
            a.board(&["park", &id, "--tier", "fast", "--plan-reviewer", "reader"])
                .ok();
            a.board(&["queue", &id]).ok();
        } else {
            a.board(&["queue", &id, "--tier", "fast", "--plan-reviewer", "reader"])
                .ok();
        }

        act(&bin, "claude", number, None);
        let started = board_run(&a, &bin, &[]);
        assert_eq!(started.code, 1, "{started:?}");
        said(
            &started.stdout,
            number,
            "started: the run ended without a report (exit 0); tried start, continue, restart",
        );
        let start = launches(&bin, "claude")[0].last().unwrap().clone();

        act(&bin, "claude", number, Some("report"));
        let restarted = board_run(&a, &bin, &["--restart", &id]);
        assert_eq!(restarted.code, 0, "{restarted:?}");
        said(&restarted.stdout, number, "reported");
        let restart = args(&bin, "claude").pop().unwrap();
        launches(&bin, "claude");

        for (is_restart, prompt) in [(false, start), (true, restart)] {
            assert_eq!(
                prompt,
                worker_prompt(BriefId::new(number), kind, is_restart, Harness::Claude)
            );
            assert!(prompt.contains("Ignore any ## Worker protocol section in older briefs."));
            assert!(!prompt.contains(stale));
            assert!(prompt.contains(&format!("`board review {id}`")));
            assert!(prompt.contains(&format!("`board block {id} \"<question>\"`")));
            assert!(prompt.contains(policy), "{prompt}");
            assert!(!prompt.contains(&format!("`  after {id}`")), "{prompt}");
            assert!(!prompt.contains("board ls briefs"), "{prompt}");
            assert_eq!(
                prompt.contains(&format!("`board report {id} --not-built`")),
                kind != BriefKind::Full,
                "{prompt}"
            );
            assert!(!prompt.contains("--build-reviewer <name>"), "{prompt}");
            assert!(
                prompt.contains(&format!("`board report {id} --build-reviewer subagent`")),
                "{prompt}"
            );
            assert_eq!(
                prompt.contains(&format!(
                    "If `board` refuses because another brief waits on {id}, block instead"
                )),
                kind != BriefKind::Full,
                "{prompt}"
            );
        }
    }
}

#[test]
fn restart_publishes_the_new_agent_without_the_old_id_before_starting_it() {
    for first in [
        None,
        Some(b"{\"type\":\"thread.started\",\"thread_id\":\"th-new\"}\n".as_slice()),
    ] {
        let world = World::new();
        let a = world.a();
        let bin = bin(&world);
        a.write("agents.md", RESTART_ROSTER);
        fake(&bin, "codex");
        queued(&a, 1, &[], &[]);
        a.board(&["next"]).ok();
        started_with_agent(&a, "old", Some("run-old"));
        set(&bin, "codex", "code", "7");
        let gate = bin.join("codex.first");
        fifo(&gate);
        // The gate is the first launch's only: a continue prints nothing.
        set(&bin, "codex", "act", "/bin/rm -f \"$0.first\"\n");
        let (mut child, mut stderr) = spawn_run(&a, &bin, &["--restart", "1"]);
        // The fake is running but cannot print a first line until we release its FIFO.
        let first_line = gate.clone();
        let mut input = worker_event(&mut child, "its first-line FIFO", move || {
            File::options().write(true).open(first_line)
        })
        .unwrap();
        let text = brief(&world, 1);
        let during = if let Some(first) = first {
            // `cat` forwards the line but waits for EOF before the fake can exit.
            input.write_all(first).unwrap();
            let run = worker_event(&mut child, "its published run id", move || {
                noted(&mut stderr, 1)
            });
            Some((run, brief(&world, 1)))
        } else {
            None
        };
        drop(input);
        let output = child.wait_with_output().unwrap();
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        // A restart call adds a continue when it can, and no second restart.
        said(
            &output.stdout,
            1,
            if first.is_some() {
                "started: the run ended without a report (exit 7); tried restart, continue"
            } else {
                "started: the run ended without a report (exit 7); tried restart"
            },
        );
        assert_eq!(header(&text, "builder").as_deref(), Some("other"));
        assert_eq!(header(&text, "run"), None);
        assert_eq!(header(&text, "tried").as_deref(), Some("old"));
        assert!(!gate.exists());
        let all = launches(&bin, "codex");
        assert_eq!(all.len(), 1 + usize::from(first.is_some()), "{all:?}");
        let started = &all[0];
        let expected = worker_prompt(BriefId::new(1), BriefKind::Full, true, Harness::Codex);
        assert_eq!(started.last(), Some(&expected));
        let (opening, _) = expected.split_once("\n\n## Worker protocol\n").unwrap();
        assert!(opening.ends_with(CODEX_RETRY));

        if let Some((run, during)) = during {
            assert_eq!(run, "th-new");
            assert_eq!(header(&during, "run").as_deref(), Some("th-new"));
            fs::remove_file(bin.join("codex.code")).unwrap();
            act(&bin, "codex", 1, Some("report"));
            let resumed = board_run(&a, &bin, &["--continue", "1", "finish"]);
            assert_eq!(resumed.code, 0, "{resumed:?}");
            said(&resumed.stdout, 1, "reported");
            let resumed = args(&bin, "codex");
            assert!(resumed.iter().any(|arg| arg == "resume"));
            assert_eq!(resumed[resumed.len() - 2], "th-new");
        } else {
            assert_eq!(header(&brief(&world, 1), "run"), None);
            let ran = board_run(&a, &bin, &["--continue", "1", "finish"]);
            assert_eq!(ran.code, 1, "{ran:?}");
            assert!(
                ran.stderr
                    .contains("its header has no `builder:` or no `run:`")
            );
            said(
                &ran.stdout,
                1,
                "started: the run ended without a report (exit 7); tried restart",
            );
        }
    }
}

#[test]
fn restart_refuses_every_other_status_and_conflicts_with_continue() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    a.write("agents.md", RESTART_ROSTER);
    fake(&bin, "claude");
    for (id, dir, status) in [
        ("1", "", "draft"),
        ("2", "parked/", "parked"),
        ("3", "", "queued"),
        ("4", "", "blocked"),
        ("5", "", "reported"),
        ("6", "done/", "filed"),
    ] {
        a.write(
            &format!("proj/briefs/{dir}{id}-fix-it.md"),
            format!("id: {id}\nstatus: {status}\n\n{SECTIONS}"),
        );
        assert_eq!(
            board_run(&a, &bin, &["--restart", id]).failed(1),
            format!("board: run --restart {id}: it is {status}, not started\n")
        );
    }
    assert!(
        board_run(&a, &bin, &["--restart", "4", "--continue", "4", "go on"])
            .failed(2)
            .contains("cannot be used with")
    );
    assert!(!bin.join("claude.args").exists());
}

/// A harness that cannot be started after the claim blocks the brief with
/// the reason.
#[test]
fn a_run_that_cannot_start_blocks_its_brief() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    a.write("agents.md", ROSTER);
    fake(&bin, "codex");
    queued(&a, 1, &[], &[]);
    // The state directory is a file: no result file can be made there.
    let state = world.dir().join("state");
    fs::write(&state, "").unwrap();
    let ran = run(a
        .command()
        .env("PATH", &bin)
        .env("XDG_STATE_HOME", &state)
        .arg("run"));
    assert_eq!(ran.code, 0, "{ran:?}");
    said(&ran.stdout, 1, "blocked");
    let text = brief(&world, 1);
    assert_eq!(header(&text, "status").as_deref(), Some("blocked"));
    assert!(
        text.contains("board run: could not start codex-std: cannot make "),
        "{text}"
    );
    assert!(!bin.join("codex.args").exists());
}

/// `--tier` on `queue` and `park`; refused on a parked brief's release,
/// as `--after` is, and a usage error for what is no tier.
#[test]
fn worker_is_set_at_queue_or_park_and_not_at_the_release() {
    let world = World::with_planner();
    let a = world.a();
    queued(&a, 1, &[], &["--tier", "deep"]);
    assert_eq!(header(&brief(&world, 1), "tier").as_deref(), Some("deep"));
    a.board(&["new", "brief", "fix-it"]).ok();
    let file = "proj/briefs/2-fix-it.md";
    a.write_body(file, "", SECTIONS);
    assert_eq!(
        a.board(&["park", "2", "--tier", "fast", "--plan-reviewer", "reader"])
            .ok(),
        "parked 2\n"
    );
    let parked =
        String::from_utf8(world.remote_file("proj/briefs/parked/2-fix-it.md").unwrap()).unwrap();
    assert_eq!(header(&parked, "tier").as_deref(), Some("fast"));
    assert_eq!(
        a.board(&["queue", "2", "--tier", "deep"]).failed(1),
        "board: queue 2: it is parked: --after, --tier, --planner and --plan-reviewer belong \
         on `park`, and `board after` changes what it waits on\n"
    );
    assert_eq!(a.board(&["queue", "--parked", "--tier", "deep"]).code, 2);
    assert_eq!(a.board(&["queue", "2", "--tier", "quick"]).code, 2);
    assert_eq!(a.board(&["queue", "2"]).ok(), "queued 2\n");
}

/// The session stops a run by ending `board run`: the harness ends with
/// it, a SIGKILL included, which no handler sees.
#[test]
fn a_stopped_run_ends_its_harness() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    a.write("agents.md", ROSTER);
    fake(&bin, "codex");
    set(
        &bin,
        "codex",
        "first",
        "{\"type\":\"thread.started\",\"thread_id\":\"th-1\"}\n",
    );
    hold(&bin, "codex");
    queued(&a, 1, &[], &[]);
    let (mut child, mut stderr) = spawn_run(&a, &bin, &[]);
    assert_eq!(noted(&mut stderr, 1), "th-1");
    let pid = fs::read_to_string(bin.join("codex.pid")).unwrap();
    let pid = pid.trim();
    assert!(alive(pid));
    child.kill().unwrap();
    child.wait().unwrap();
    // A bounded poll: nothing announces another process's end to the
    // test. The watcher ends it as soon as the pipe closes.
    let gone = (0..500).any(|_| {
        if alive(pid) {
            std::thread::sleep(std::time::Duration::from_millis(10));
            false
        } else {
            true
        }
    });
    assert!(gone, "the harness {pid} outlived board run");
}

fn alive(pid: &str) -> bool {
    #[expect(clippy::disallowed_methods, reason = "a test probe, never git")]
    let status = Command::new("kill")
        .args(["-0", pid])
        .stderr(Stdio::null())
        .status()
        .unwrap();
    status.success()
}

/// A process the harness leaves behind with its stdout keeps the pipe
/// open: `board run` still ends with the harness, and says the output was
/// not copied whole.
#[test]
fn a_process_the_harness_leaves_does_not_hold_up_the_run() {
    let world = World::new();
    let a = world.a();
    let bin = bin(&world);
    a.write("agents.md", ROSTER);
    fake(&bin, "codex");
    #[expect(clippy::disallowed_methods, reason = "a test fixture, never git")]
    let status = Command::new("mkfifo")
        .arg(bin.join("codex.left"))
        .status()
        .unwrap();
    assert!(status.success());
    // Left running with the harness's stdout, until the test writes.
    set(&bin, "codex", "act", "( read -r _ < \"$0.left\" ) &\n");
    queued(&a, 1, &[], &[]);
    let ran = board_run(&a, &bin, &[]);
    assert_eq!(ran.code, 1, "{ran:?}");
    said(
        &ran.stdout,
        1,
        "started: the run ended without a report (exit 0); tried start, restart",
    );
    assert!(
        ran.stderr.contains("its output not copied whole to ")
            && ran
                .stderr
                .contains("a process the harness left still holds its output open"),
        "{ran:?}"
    );
    fs::OpenOptions::new()
        .write(true)
        .open(bin.join("codex.left"))
        .unwrap()
        .write_all(b"go\n")
        .unwrap();
}
