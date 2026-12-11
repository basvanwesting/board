//! The TUI's actions through its whole runtime (worker, watcher, editor,
//! yank) and the real write loop: a remote and two clones, keys given up
//! front, a screen in memory (`board::tui::run_headless`). What comes back
//! is checked on the remote, on the other clone and in what the editor and
//! the clipboard were handed (SPEC.md, TUI).
//!
//! The TUI is a library call, so its git and its editor inherit this
//! process's environment, where the binary's tests clear it per process.
//! This test is its own `main` (`harness = false`, one thread), so it sets
//! the environment once, before anything else runs, to keep the
//! developer's home, git configuration, editor and clipboard out.

mod common;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use board::tui::Work;
use board::{BacklogId, Board, BriefId, ChoreId, Env};
use common::{Machine, World, quote};

/// The TUI on machine `machine`'s board with these keys; what it wrote to
/// the terminal outside its frames.
fn tui(machine: &Machine, keys: &str) -> Vec<u8> {
    board::tui::run_headless(board_of(machine), keys).expect("the TUI ran")
}

/// Machine `machine`'s board.
fn board_of(machine: &Machine) -> Board {
    Board::open(
        Env {
            home: machine.home(),
            root: machine.data(),
            cwd: machine.proj(),
            state: machine.home().join(".local/state"),
            board: None,
        },
        Box::new(|_| {}),
    )
    .expect("the machine's board")
}

/// What the TUI writes to turn the terminal's mouse capture and bracketed
/// paste on or off.
fn capture(on: bool) -> Vec<u8> {
    use ratatui::crossterm::event::{
        DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
    };
    let mut bytes = Vec::new();
    if on {
        ratatui::crossterm::execute!(bytes, EnableMouseCapture, EnableBracketedPaste)
    } else {
        ratatui::crossterm::execute!(bytes, DisableMouseCapture, DisableBracketedPaste)
    }
    .expect("into a Vec");
    bytes
}

fn script(path: &Path, body: &str) {
    fs::write(path, format!("#!/bin/sh\n{body}")).expect("write a script");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod");
}

fn text(bytes: Option<Vec<u8>>) -> String {
    String::from_utf8(bytes.expect("the file is there")).expect("UTF-8")
}

fn main() {
    let world = World::with_planner();
    let a = world.a();
    let b = world.b();
    let bin = world.dir().join("bin");
    fs::create_dir(&bin).expect("mkdir");
    // A clipboard that keeps each text it is given, one per line.
    let clipboard = world.dir().join("clipboard");
    script(
        &bin.join("wl-copy"),
        &format!(
            "{{ cat; echo; }} >>{}\n",
            quote(&clipboard.to_string_lossy())
        ),
    );
    // An editor that notes its arguments and adds a line to the file's body.
    let editor_args = world.dir().join("editor-args");
    let editor = bin.join("editor");
    script(
        &editor,
        &format!(
            "printf '%s\\n' \"$@\" >{}\n\
             printf '\\n%s\\n' 'typed in the editor' >>\"$1\"\n",
            quote(&editor_args.to_string_lossy())
        ),
    );
    let path = std::env::var_os("PATH").expect("PATH");
    let path =
        std::env::join_paths(std::iter::once(bin.clone()).chain(std::env::split_paths(&path)))
            .expect("a PATH");
    // SAFETY: `harness = false`: no other thread exists yet to read the
    // environment while it is written.
    unsafe {
        std::env::set_var("HOME", a.home());
        std::env::set_var("GIT_CONFIG_SYSTEM", "/dev/null");
        std::env::set_var("GIT_CONFIG_GLOBAL", world.dir().join("gitconfig"));
        std::env::set_var("GIT_CEILING_DIRECTORIES", world.dir());
        std::env::set_var("PATH", path);
        std::env::set_var("EDITOR", &editor);
        // The fake `wl-copy` is the one that runs, found on `PATH`.
        std::env::set_var("WAYLAND_DISPLAY", "board-test");
    }

    for chore in ["first", "second", "third", "fourth"] {
        a.board(&["add", "chore", chore, "--group", "home", "--check", "x"])
            .ok();
    }
    // A commit of b's that a has not fetched: a's writes merge it.
    assert_eq!(b.board(&["add", "backlog", "from b"]).ok(), "b1\n");

    // d, y: done on the clone, then the input ends, and the quit sends the
    // sync the done owes, after b's commit, and waits for it.
    tui(&a, "3jdy");
    assert_eq!(
        world.remote_files("proj/chores"),
        [
            "proj/chores/c1.md",
            "proj/chores/c3.md",
            "proj/chores/c4.md"
        ]
    );
    assert_eq!(world.remote_log()[0], "proj: done c2");
    assert_eq!(
        a.file("proj/backlog/b1.md"),
        world.remote_file("proj/backlog/b1.md")
    );
    b.board(&["sync"]).ok();
    assert_eq!(
        b.board(&["ls", "chores"]).ok(),
        a.board(&["ls", "chores"]).ok()
    );

    // x, then a no, an Esc, a ctrl-c: nothing runs.
    let before = world.remote_main();
    tui(&a, "4xn4x\x1b4x\x03");
    assert_eq!(world.remote_main(), before);

    // J/K: no keys of the TUI's since items have no order; nothing runs.
    let before = world.remote_main();
    tui(&a, "3JJKJ");
    assert_eq!(world.remote_main(), before);
    assert_eq!(
        a.board(&["ls", "chores"]).ok(),
        "## home\nc1 first. Check: x\nc3 third. Check: x\nc4 fourth. Check: x\n"
    );

    // e: the editor on c1's own file; on return a sync commits what it
    // added. The mouse and the paste are captured while the TUI runs and
    // given back around the editor.
    let raw = tui(&a, "3gge");
    let (on, off) = (capture(true), capture(false));
    assert_eq!(raw, [&on[..], &off, &on, &off].concat());
    let args = fs::read_to_string(&editor_args).expect("the editor ran");
    assert_eq!(
        args,
        format!("{}\n", a.data().join("proj/chores/c1.md").display())
    );
    let c1 = text(world.remote_file("proj/chores/c1.md"));
    assert!(c1.ends_with("# first\n\ntyped in the editor\n"), "{c1}");
    assert_eq!(
        world.remote_log()[..2],
        ["board: hand edits", "proj: done c2"]
    );

    // y, Y: the id and the line, through OSC 52 and the clipboard helper.
    let raw = tui(&a, "4yY");
    assert_eq!(
        raw,
        [
            &on[..],
            b"\x1b]52;c;YjE=\x07\x1b]52;c;YjEgZnJvbSBi\x07",
            &off
        ]
        .concat()
    );
    assert_eq!(
        fs::read_to_string(&clipboard).expect("wl-copy ran"),
        "b1\nb1 from b\n"
    );
    // A yank writes nothing.
    assert_eq!(a.status(), "");

    // yy: the whole item, what `board show` prints, after the id of the
    // first y: a chore with a body, an open brief, a filed one. A chore is
    // its file, as a brief is.
    let chore = a
        .board_with_input(
            &[
                "add",
                "chore",
                "Wash the car",
                "--group",
                "Home",
                "--check",
                "it shines",
                "--body",
            ],
            b"first the wheels\n  - front\n  - back\n",
        )
        .ok();
    let chore = chore.trim_end();
    let path = a.board(&["new", "brief", "yank-me"]).ok();
    let open = path
        .trim_end()
        .rsplit('/')
        .next()
        .unwrap()
        .split('-')
        .next()
        .unwrap()
        .to_owned();
    a.write(
        "proj/briefs/done/77-old-one.md",
        "id: 77\nstatus: filed\n\n# Old\n## Report\nall done\n",
    );
    a.board(&["sync"]).ok();
    for (keys, id) in [
        ("3/Wash\ryy", chore),
        ("2/yank-me\ryy", open.as_str()),
        ("2]]/old-one\ryy", "77"),
    ] {
        fs::write(&clipboard, "").expect("empty the clipboard");
        tui(&a, keys);
        let show = a.board(&["show", id]).ok();
        assert_eq!(
            fs::read_to_string(&clipboard).expect("wl-copy ran"),
            format!("{id}\n{show}\n"),
            "{keys:?}"
        );
    }
    fs::write(&clipboard, "").expect("empty the clipboard");
    tui(&a, "3/Wash\ryy");
    let file = text(a.file(&format!("proj/chores/{chore}.md")));
    assert!(file.starts_with(&format!("id: {chore}\n")), "{file}");
    assert_eq!(
        fs::read_to_string(&clipboard).expect("wl-copy ran"),
        format!("{chore}\n{file}\n")
    );
    assert_eq!(a.status(), "");

    // d + y and x + y, then the end of the input: both commits on the
    // remote, by the sync the quit sends.
    let fold = added(&a, &["add", "chore", "Fold the towels", "--group", "home"]);
    let shed = added(&a, &["add", "backlog", "Sort the shed"]);
    a.board(&["sync"]).ok();
    tui(&a, "3/Fold\rdy4/Sort\rxy");
    assert_eq!(world.remote_file(&format!("proj/chores/{fold}.md")), None);
    assert_eq!(world.remote_file(&format!("proj/backlog/{shed}.md")), None);
    let log = world.remote_log();
    assert!(log[..2].contains(&format!("proj: done {fold}")), "{log:?}");
    assert!(
        log[..2].contains(&format!("proj: dropped {shed}")),
        "{log:?}"
    );

    // The worker, given what the state sends for a done and a drop: each
    // committed on the clone and not pushed; the count, with the remote out
    // of reach, says so with no fetch; the sync after takes both out.
    let worker = |jobs| {
        board::tui::work_headless(board_of(&a), jobs)
            .into_iter()
            .map(|answer| answer.expect("the job ran"))
            .collect::<Vec<String>>()
    };
    let fold = added(&a, &["add", "chore", "Fold the sheets", "--group", "home"]);
    let shed = added(&a, &["add", "backlog", "Sweep the shed"]);
    a.board(&["sync"]).ok();
    let before = world.remote_main();
    worker(vec![Work::Done(chore_id(&fold))]);
    assert_eq!(a.file(&format!("proj/chores/{fold}.md")), None);
    assert_eq!(a.status(), "");
    assert_eq!(a.log()[0], format!("proj: done {fold}"));
    assert_eq!(world.remote_main(), before);
    a.set_online(false);
    assert_eq!(worker(vec![Work::Count]), ["1 unpushed, 0 behind"]);
    a.set_online(true);
    worker(vec![Work::Drop(backlog_id(&shed))]);
    assert_eq!(a.log()[0], format!("proj: dropped {shed}"));
    assert_eq!(world.remote_main(), before);
    worker(vec![Work::Sync]);
    assert_eq!(world.remote_main(), a.main());
    assert_eq!(world.remote_file(&format!("proj/chores/{fold}.md")), None);
    assert_eq!(world.remote_file(&format!("proj/backlog/{shed}.md")), None);

    // F on a queued brief: on the remote at once.
    let second = queued(&a, "go-second");
    queued(&a, "go-first");
    worker(vec![Work::First(BriefId::new(second))]);
    assert_eq!(world.remote_main(), a.main());
    assert_eq!(world.remote_log()[0], format!("proj: {second} first"));

    // `a`, a line, Enter, the end of the input: the talk is on the remote,
    // the line its title and its first, the owner's, entry.
    let talks = world.remote_files("proj/talks");
    tui(&a, "aWash the windows\r");
    let added: Vec<String> = world
        .remote_files("proj/talks")
        .into_iter()
        .filter(|file| !talks.contains(file))
        .collect();
    assert_eq!(added.len(), 1, "{added:?}");
    let talk = text(world.remote_file(&added[0]));
    assert!(talk.contains("\nstatus: discussing\n"), "{talk}");
    assert!(talk.contains("\n# Wash the windows\n"), "{talk}");
    assert!(talk.ends_with(" owner\n\nWash the windows\n"), "{talk}");

    // The worker, given an add: its answer names the new talk.
    let [answer] = &board::tui::work_headless(
        board_of(&a),
        vec![Work::AddTalk("Clean the gutter".to_owned())],
    )[..] else {
        panic!("one answer");
    };
    let said = answer.clone().expect("added");
    let id = said.strip_prefix("add ").expect("add <id>");
    let talk = text(world.remote_file(&format!("proj/talks/{id}.md")));
    assert!(talk.contains("\n# Clean the gutter\n"), "{talk}");
    assert!(talk.ends_with(" owner\n\nClean the gutter\n"), "{talk}");

    // Offline the add is refused and leaves nothing on the clone.
    a.set_online(false);
    let main = a.main();
    let [answer] = &board::tui::work_headless(
        board_of(&a),
        vec![Work::AddTalk("Paint the fence".to_owned())],
    )[..] else {
        panic!("one answer");
    };
    assert!(answer.is_err(), "{answer:?}");
    assert_eq!(a.main(), main);
    assert_eq!(a.status(), "");
    a.set_online(true);

    // Work::Drop on a backlog item waited on by a brief is refused with the
    // waiting brief and `board after`, leaving the item on the board.
    let held = self::added(&a, &["add", "backlog", "Held by brief"]);
    let waiting = queued(&a, "waits-on-backlog");
    a.board(&["after", &waiting.to_string(), &held]).ok();
    let [answer] =
        &board::tui::work_headless(board_of(&a), vec![Work::Drop(backlog_id(&held))])[..]
    else {
        panic!("one answer");
    };
    let error = answer.as_ref().expect_err("refused while a brief waits");
    assert!(
        error.contains(&format!("drop {held}:"))
            && error.contains(&format!("brief {waiting} waits on it"))
            && error.contains(&format!("board after {waiting} <id>")),
        "{error}"
    );
    assert!(
        world
            .remote_file(&format!("proj/backlog/{held}.md"))
            .is_some()
    );
}

/// The id a write that adds prints.
fn added(machine: &Machine, args: &[&str]) -> String {
    machine.board(args).ok().trim_end().to_owned()
}

fn chore_id(id: &str) -> ChoreId {
    id.parse().expect("a chore id")
}

fn backlog_id(id: &str) -> BacklogId {
    id.parse().expect("a backlog id")
}

/// A new brief, written and queued; its number.
fn queued(machine: &Machine, slug: &str) -> u32 {
    let path = machine.board(&["new", "brief", slug]).ok();
    let name = path.trim_end().rsplit('/').next().expect("a file name");
    let number: u32 = name
        .split('-')
        .next()
        .and_then(|number| number.parse().ok())
        .expect("a number");
    let file = format!("proj/briefs/{name}");
    let mut bytes = machine.file(&file).expect("the brief is there");
    bytes.extend_from_slice(
        b"# A brief\n\n## Task\nt\n## Design\nd\n## Premises\np\n\
          ## Out of scope\no\n## Verification\nv\n\
          ## Not doable by the worker\nn\n",
    );
    machine.write(&file, bytes);
    machine
        .board(&["queue", &number.to_string(), "--plan-reviewer", "reader"])
        .ok();
    number
}
