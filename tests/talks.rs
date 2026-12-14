//! Talks through the binary: `add talk`, `ask`, `amend`, `file`,
//! `retitle`, `show` and `ls talks`, the refusals, `--local`, the next id,
//! and a talk as what a brief or an item waits on or came from.

mod common;

use common::{Machine, World};

const SECTIONS: &str = "# A brief\n\n## Task\nt\n## Design\nd\n## Premises\np\n\
                        ## Out of scope\no\n## Verification\nv\n\
                        ## Not doable by the worker\nn\n";

/// Every stamp as `<time>`: the binary stamps the real clock's second.
fn mask(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::new();
    let mut at = 0;
    while at < bytes.len() {
        let stamp = bytes.get(at..at + 20).is_some_and(|word| {
            word.iter().enumerate().all(|(i, b)| match i {
                4 | 7 => *b == b'-',
                10 => *b == b'T',
                13 | 16 => *b == b':',
                19 => *b == b'Z',
                _ => b.is_ascii_digit(),
            })
        });
        if stamp {
            out.push_str("<time>");
            at += 20;
        } else {
            let c = text[at..].chars().next().unwrap();
            out.push(c);
            at += c.len_utf8();
        }
    }
    out
}

fn text(bytes: Option<Vec<u8>>) -> String {
    String::from_utf8(bytes.expect("the file is there")).unwrap()
}

#[track_caller]
fn add_talk(machine: &Machine, title: &str, words: &str) -> String {
    machine
        .board_with_input(&["add", "talk", title], words.as_bytes())
        .ok()
}

#[track_caller]
fn with_input(machine: &Machine, args: &[&str], input: &str) -> String {
    machine.board_with_input(args, input.as_bytes()).ok()
}

/// The talk's file on the remote and in the clone, which must agree.
#[track_caller]
fn talk_file(world: &World, machine: &Machine, path: &str) -> String {
    let remote = text(world.remote_file(&format!("proj/talks/{path}")));
    assert_eq!(text(machine.file(&format!("proj/talks/{path}"))), remote);
    remote
}

#[test]
fn a_talk_walks_from_the_owner_s_words_to_filed() {
    let world = World::new();
    let a = world.a();
    assert_eq!(add_talk(&a, "Dark mode", "I want dark mode.\n"), "t1\n");
    assert_eq!(
        mask(&talk_file(&world, &a, "t1.md")),
        "id: t1\nstatus: discussing\ncreated: <time>\n\n# Dark mode\n\n## Talk\n\n\
         ### <time> owner\n\nI want dark mode.\n"
    );
    assert_eq!(
        with_input(&a, &["ask", "t1"], "Light too?\n\n- yes\n- no\n"),
        "asked t1\n"
    );
    assert_eq!(
        with_input(&a, &["amend", "t1"], "Yes.\n"),
        "amended t1, resumed\n"
    );
    assert_eq!(with_input(&a, &["ask", "t1"], "Which key?"), "asked t1\n");
    assert_eq!(
        with_input(&a, &["ask", "t1"], "Or a setting?"),
        "asked t1\n"
    );
    assert_eq!(
        with_input(&a, &["amend", "t1"], "A key."),
        "amended t1, resumed\n"
    );
    // On a discussing talk the owner adds, and the status stays.
    assert_eq!(with_input(&a, &["amend", "t1"], "And F2."), "amended t1\n");
    assert_eq!(
        a.board(&["file", "t1", "became 4 and 5"]).ok(),
        "filed t1\n"
    );
    assert_eq!(a.file("proj/talks/t1.md"), None);
    assert_eq!(world.remote_file("proj/talks/t1.md"), None);
    assert_eq!(
        mask(&talk_file(&world, &a, "done/t1.md")),
        "id: t1\nstatus: filed\ncreated: <time>\nasked: <time>\nfiled: <time>\n\n\
         # Dark mode\n\n## Talk\n\n\
         ### <time> owner\n\nI want dark mode.\n\n\
         ### <time> planner\n\nLight too?\n\n- yes\n- no\n\n\
         ### <time> owner\n\nYes.\n\n\
         ### <time> planner\n\nWhich key?\n\n\
         ### <time> planner\n\nOr a setting?\n\n\
         ### <time> owner\n\nA key.\n\n\
         ### <time> owner\n\nAnd F2.\n\n\
         ### <time> filed\n\nbecame 4 and 5\n"
    );
    assert_eq!(
        world.remote_log()[..8],
        [
            "proj: filed t1",
            "proj: amended t1",
            "proj: amended t1",
            "proj: asked t1",
            "proj: asked t1",
            "proj: amended t1",
            "proj: asked t1",
            "proj: add t1",
        ]
    );
    assert_eq!(a.board(&["lint"]).ok(), "ok\n");
}

/// A talk opened by the planner's question about a brief's report or a
/// backlog item: `from:`, asked from its creation, and the question its
/// one entry, the planner's. (Without `--from`, the walk above: the
/// owner's words, discussing.)
#[test]
fn a_talk_from_a_brief_or_an_item_starts_with_the_planner_s_question() {
    let world = World::new();
    let a = world.a();
    for (title, from, id) in [("Keep the clock", "126", "t1"), ("Cache", "b41", "t2")] {
        assert_eq!(
            with_input(
                &a,
                &["add", "talk", title, "--from", from],
                "> The frame counts again.\n\nKeep it?\n"
            ),
            format!("{id}\n")
        );
        let file = talk_file(&world, &a, &format!("{id}.md"));
        assert_eq!(
            mask(&file),
            format!(
                "id: {id}\nstatus: asked\nfrom: {from}\ncreated: <time>\nasked: <time>\n\n\
                 # {title}\n\n## Talk\n\n\
                 ### <time> planner\n\n> The frame counts again.\n\nKeep it?\n"
            )
        );
        // Asked at its creation: its wait counts from then.
        let stamp = |key: &str| {
            file.lines()
                .find_map(|line| line.strip_prefix(key))
                .unwrap()
                .to_owned()
        };
        assert_eq!(stamp("asked: "), stamp("created: "));
    }
    assert_eq!(
        a.board(&["ls", "talks", "--status", "asked"]).ok(),
        "t1 asked Keep the clock  (from 126)\nt2 asked Cache  (from b41)\n"
    );
    assert!(
        a.board(&["ls"])
            .ok()
            .starts_with("# talks\nt1 asked Keep the clock  (from 126)\n")
    );

    // The owner's answer resumes it; `from:` stays through every command.
    assert_eq!(
        with_input(&a, &["amend", "t1"], "Keep it.\n"),
        "amended t1, resumed\n"
    );
    assert_eq!(
        a.board(&["retitle", "t1", "Keep the frame's clock"]).ok(),
        "retitled t1\n"
    );
    assert_eq!(with_input(&a, &["ask", "t1"], "Also b?\n"), "asked t1\n");
    assert_eq!(a.board(&["file", "t1", "kept as built"]).ok(), "filed t1\n");
    assert_eq!(
        mask(&talk_file(&world, &a, "done/t1.md")),
        "id: t1\nstatus: filed\nfrom: 126\ncreated: <time>\nasked: <time>\nfiled: <time>\n\n\
         # Keep the frame's clock\n\n## Talk\n\n\
         ### <time> planner\n\n> The frame counts again.\n\nKeep it?\n\n\
         ### <time> owner\n\nKeep it.\n\n\
         ### <time> planner\n\nAlso b?\n\n\
         ### <time> filed\n\nkept as built\n"
    );
    assert_eq!(
        a.board(&["ls", "talks", "--status", "filed"]).ok(),
        "t1 filed Keep the frame's clock  (from 126)\n"
    );
    assert_eq!(a.board(&["lint"]).ok(), "ok\n");
}

/// A chore is the user's own action and a talk takes a question by `ask`:
/// `--from` names neither, refused before stdin is read or anything written.
#[test]
fn a_talk_does_not_come_from_a_chore_or_a_talk() {
    let world = World::new();
    let a = world.a();
    let before = world.remote_main();
    for from in ["c12", "t7"] {
        let ran = a.board_with_input(&["add", "talk", "x", "--from", from], b"Q?\n");
        assert_eq!(ran.code, 2, "{ran:?}");
        assert!(
            ran.stderr.contains(&format!(
                "`{from}` is not a brief number or a backlog id like 128 or b41"
            )),
            "{}",
            ran.stderr
        );
        assert_eq!(world.remote_main(), before);
        assert_eq!(world.remote_blobs("proj/talks"), []);
        assert_eq!(a.file("proj/talks/t1.md"), None);
    }
}

/// The clone's and the remote's talk files and the remote's tip, to show
/// a refusal changed nothing.
fn state(world: &World, machine: &Machine) -> (Vec<(String, Vec<u8>)>, String, String) {
    let clone: Vec<u8> = ["t1.md", "done/t2.md"]
        .iter()
        .flat_map(|path| {
            machine
                .file(&format!("proj/talks/{path}"))
                .unwrap_or_default()
        })
        .collect();
    (
        world.remote_blobs("proj/talks"),
        String::from_utf8_lossy(&clone).into_owned(),
        world.remote_main(),
    )
}

/// An open talk t1 and a filed talk t2, with a brief 1 reported.
fn setup(world: &World) -> Machine<'_> {
    let a = world.a();
    add_talk(&a, "Open", "words\n");
    add_talk(&a, "Closed", "words\n");
    a.board(&["file", "t2", "dropped"]).ok();
    a
}

#[test]
fn every_refusal_changes_nothing() {
    let world = World::new();
    let a = setup(&world);
    let before = state(&world, &a);
    let refusals: [(&[&str], Option<&str>, i32, &str); 22] = [
        // A filed talk is a closed record.
        (
            &["ask", "t2"],
            Some("q"),
            1,
            "board: ask t2: it is filed, a closed record; a new talk takes it up again\n",
        ),
        (
            &["amend", "t2"],
            Some("a"),
            1,
            "board: amend t2: it is filed, a closed record; a new talk takes it up again\n",
        ),
        (
            &["retitle", "t2", "New"],
            None,
            1,
            "board: retitle t2: it is filed, a closed record; a new talk takes it up again\n",
        ),
        (
            &["file", "t2", "again"],
            None,
            1,
            "board: file t2: it is filed, a closed record; a new talk takes it up again\n",
        ),
        // What no talk takes.
        (
            &["amend", "t1", "--replace"],
            Some("a"),
            2,
            "board: amend t1: --replace is for a chore's or backlog item's body or a draft or parked brief; a talk's turns are a record of what was said when\n",
        ),
        (
            &["file", "t1"],
            None,
            2,
            "board: file t1: say what became of it, as `board file t1 \"became 40, 41\"`\n",
        ),
        (
            &["file", "t1", "x", "--no-commits"],
            None,
            2,
            "board: file t1: --no-commits and --not-built are for a brief; a talk has no commits\n",
        ),
        (
            &["file", "t1", "x", "--not-built"],
            None,
            2,
            "board: file t1: --no-commits and --not-built are for a brief; a talk has no commits\n",
        ),
        (
            &["file", "1", "x"],
            None,
            2,
            "board: file 1: a brief takes no text; its report says what became of it\n",
        ),
        (
            &["file", "c1", "x"],
            None,
            2,
            "board: file c1: file is for a brief or a talk; `done` a chore, `drop` a backlog item\n",
        ),
        (
            &["retitle", "t1", "--check", "x"],
            None,
            2,
            "board: retitle t1: a talk has no check\n",
        ),
        (
            &["retitle", "t1", "New", "--check", "x"],
            None,
            2,
            "board: retitle t1: a talk has no check\n",
        ),
        (
            &["after", "t1", "c1"],
            None,
            1,
            "board: after t1: a talk waits on nothing; a brief, a chore or a backlog item may wait on it\n",
        ),
        (
            &["after", "t1", "--none"],
            None,
            1,
            "board: after t1: a talk waits on nothing; a brief, a chore or a backlog item may wait on it\n",
        ),
        (
            &["add", "talk", "x", "--local"],
            Some("w"),
            2,
            "board: add talk --local: add talk needs the remote (it is pushed or refused), so run it without --local\n",
        ),
        (
            &["add", "talk", "x"],
            Some(" \n"),
            2,
            "board: add talk: no text on stdin, which is where it is read from\n",
        ),
        (
            &["ask", "t1"],
            Some("x\n## Design\n"),
            1,
            "board: ask t1: the line `## Design` outside a code fence would start a section of its own; use `###` for a heading\n",
        ),
        (
            &["amend", "t1"],
            Some("```\nopen"),
            1,
            "board: amend t1: a code fence is opened and not closed, which would make the sections after it quoted text\n",
        ),
        (
            &["ask", "t9"],
            Some("q"),
            1,
            "board: ask t9: no such talk\n",
        ),
        (&["show", "t9"], None, 1, "board: show t9: no such talk\n"),
        (
            &["ls", "talks", "--status", "queued"],
            None,
            2,
            "board: --status: `queued` is not a talk status (discussing, asked, filed)\n",
        ),
        (
            &["ls", "talks", "--status", "unpushed"],
            None,
            2,
            "board: --status: `unpushed` is not a talk status (discussing, asked, filed)\n",
        ),
    ];
    for (args, input, code, said) in refusals {
        let ran = match input {
            Some(input) => a.board_with_input(args, input.as_bytes()),
            None => a.board(args),
        };
        assert_eq!(ran.failed(code), said, "{args:?}");
        assert_eq!(state(&world, &a), before, "{args:?}");
    }
    // `done`, `drop` and `group` take no talk id: the id is refused where
    // it is read, or by `drop`, which takes a backlog item or a brief, with
    // the command a talk takes.
    for args in [
        &["done", "t1"][..],
        &["drop", "t1"],
        &["group", "t1", "--to", "Later"],
    ] {
        let said = a.board(args).failed(2);
        assert!(
            said.contains("`t1` is not a") || said.contains("`file` a talk"),
            "{args:?}: {said}"
        );
        assert_eq!(state(&world, &a), before, "{args:?}");
    }
}

#[test]
fn retitle_changes_an_open_talk_s_title_and_nothing_else() {
    let world = World::new();
    let a = world.a();
    add_talk(&a, "Old", "words\n");
    let before = talk_file(&world, &a, "t1.md");
    assert_eq!(a.board(&["retitle", "t1", "New"]).ok(), "retitled t1\n");
    assert_eq!(
        talk_file(&world, &a, "t1.md"),
        before.replace("# Old\n", "# New\n")
    );
    assert_eq!(a.board(&["ls", "talks"]).ok(), "t1 discussing New\n");
}

#[test]
fn show_prints_an_open_and_a_filed_talk_as_stored() {
    let world = World::new();
    let a = setup(&world);
    assert_eq!(
        a.board(&["show", "t1"]).ok(),
        talk_file(&world, &a, "t1.md")
    );
    assert_eq!(
        a.board(&["show", "t2"]).ok(),
        talk_file(&world, &a, "done/t2.md")
    );
}

#[test]
fn ls_talks_lists_the_open_ones_and_the_filed_ones_latest_first() {
    let world = World::new();
    let a = world.a();
    for title in ["one", "two", "three", "four"] {
        add_talk(&a, title, "words\n");
    }
    a.board(&["file", "t1", "dropped"]).ok();
    a.board(&["file", "t3", "became 9"]).ok();
    with_input(&a, &["ask", "t4"], "q");
    assert_eq!(
        a.board(&["ls", "talks"]).ok(),
        "t4 asked four\nt2 discussing two\n"
    );
    assert_eq!(
        a.board(&["ls", "talks", "--status", "filed"]).ok(),
        "t3 filed three\nt1 filed one\n"
    );
    assert_eq!(
        a.board(&["ls", "talks", "--status", "asked"]).ok(),
        "t4 asked four\n"
    );
    assert_eq!(
        a.board(&["ls", "talks", "--status", "discussing"]).ok(),
        "t2 discussing two\n"
    );
    // The talks are the plain board's first block; filed ones are not on it.
    a.board(&["add", "chore", "Deploy"]).ok();
    assert_eq!(
        a.board(&[]).ok(),
        "# talks\nt4 asked four\nt2 discussing two\n\n# briefs\n\n# chores\n## Default\nc1 Deploy\n\n\
         # backlog\n"
    );
    assert_eq!(a.board(&["ls"]).ok(), a.board(&[]).ok());
}

#[test]
fn local_is_taken_by_ask_amend_file_and_retitle() {
    let world = World::new();
    let a = world.a();
    add_talk(&a, "One", "words\n");
    add_talk(&a, "Two", "words\n");
    let pushed = world.remote_main();
    assert_eq!(
        a.board_with_input(&["ask", "t1", "--local"], b"q").ok(),
        "asked t1\n"
    );
    assert_eq!(
        a.board_with_input(&["amend", "t1", "--local"], b"a").ok(),
        "amended t1, resumed\n"
    );
    assert_eq!(
        a.board(&["retitle", "t1", "Uno", "--local"]).ok(),
        "retitled t1\n"
    );
    assert_eq!(
        a.board(&["file", "t2", "dropped", "--local"]).ok(),
        "filed t2\n"
    );
    // Nothing went out; the clone has it all.
    assert_eq!(world.remote_main(), pushed);
    assert!(a.file("proj/talks/done/t2.md").is_some());
    assert!(text(a.file("proj/talks/t1.md")).contains("# Uno\n"));
    a.board(&["sync"]).ok();
    assert_eq!(world.remote_main(), a.main());
    assert!(world.remote_file("proj/talks/done/t2.md").is_some());
    assert_eq!(world.remote_file("proj/talks/t2.md"), None);
}

/// History is the counter: a talk deleted by hand and synced frees no id,
/// and the other machine counts the same.
#[test]
fn the_next_talk_id_is_past_every_one_ever_given() {
    let world = World::new();
    let (a, b) = (world.a(), world.b());
    add_talk(&a, "One", "words\n");
    add_talk(&a, "Two", "words\n");
    std::fs::remove_file(a.data().join("proj/talks/t2.md")).unwrap();
    a.board(&["sync"]).ok();
    assert_eq!(world.remote_file("proj/talks/t2.md"), None);
    assert_eq!(add_talk(&a, "Three", "words\n"), "t3\n");
    assert_eq!(add_talk(&b, "Four", "words\n"), "t4\n");
}

#[test]
fn a_talk_set_aside_is_a_backlog_item_from_it() {
    let world = World::new();
    let a = world.a();
    add_talk(&a, "Later maybe", "words\n");
    assert_eq!(
        a.board(&["add", "backlog", "Later maybe", "--from", "t1"])
            .ok(),
        "b1\n"
    );
    a.board(&["file", "t1", "set aside as b1"]).ok();
    assert_eq!(
        a.board(&["ls", "backlog"]).ok(),
        "## Default\nb1 Later maybe  (from t1)\n"
    );
    assert_eq!(
        a.board(&["add", "chore", "Ask the team", "--from", "t1"])
            .ok(),
        "c1\n"
    );
    assert_eq!(a.board(&["lint"]).ok(), "ok\n");
}

/// Brief `number`, new, written and queued with `args` after its number.
#[track_caller]
fn queued(machine: &Machine, number: u32, args: &[&str]) {
    let path = machine.board(&["new", "brief", "b"]).ok();
    assert!(path.ends_with(&format!("/{number}-b.md\n")), "{path}");
    let file = format!("proj/briefs/{number}-b.md");
    machine.write_body(&file, "", SECTIONS);
    let id = number.to_string();
    machine.board(&[&["queue", &id][..], args].concat()).ok();
}

/// `board run`'s claim: the file of the brief it claimed, or what it said
/// when it claimed nothing.
#[track_caller]
fn run_claim(machine: &Machine) -> String {
    let ran = machine.board(&["run"]);
    if ran.code == 0 {
        return ran.ok().trim_end().to_owned();
    }
    format!("{}-b.md", ran.claimed())
}

#[test]
fn a_brief_after_a_talk_waits_until_the_talk_is_filed_or_gone() {
    let world = World::with_worker();
    let a = world.a();
    add_talk(&a, "Decide", "words\n");
    add_talk(&a, "Other", "words\n");
    queued(&a, 1, &["--after", "t1"]);
    assert_eq!(run_claim(&a), "queue empty, 1 waiting on t1");
    with_input(&a, &["ask", "t1"], "q");
    assert_eq!(run_claim(&a), "queue empty, 1 waiting on t1");
    assert_eq!(a.board(&["ls", "briefs"]).ok(), "1 queued b  after t1\n");
    a.board(&["file", "t1", "became 1"]).ok();
    assert_eq!(run_claim(&a), "1-b.md");
    // Reported, as a run does: a started brief holds up every claim.
    with_input(&a, &["report", "1"], "Done.");

    queued(&a, 2, &["--after", "t2"]);
    assert_eq!(run_claim(&a), "queue empty, 1 waiting on t2");
    std::fs::remove_file(a.data().join("proj/talks/t2.md")).unwrap();
    assert_eq!(run_claim(&a), "2-b.md");
    // A talk never given is refused as a target.
    assert_eq!(
        a.board(&["add", "chore", "x", "--after", "t9"]).failed(1),
        "board: add chore: t9 was never given on this board, so nothing can wait on it\n"
    );
}
