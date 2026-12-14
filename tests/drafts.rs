//! Drafting through `board` (brief 131): the sections `new brief` writes
//! to fill, a body on stdin (`new brief --body`, `amend --replace`),
//! `drop` of a draft or a parked brief, and the briefs `done` and `file`
//! of a talk name as no longer waiting.

mod common;

use common::{Machine, World};

const SECTIONS: &str = "# A brief\n\n## Task\nt\n## Design\nd\n## Premises\np\n\
                        ## Out of scope\no\n## Verification\nv\n\
                        ## Not doable by the worker\nn\n";

fn text(bytes: Option<Vec<u8>>) -> String {
    String::from_utf8(bytes.expect("the file is there")).unwrap()
}

/// What is under a brief's header on the remote.
fn body_of(world: &World, file: &str) -> String {
    let file = text(world.remote_file(file));
    file.split_once("\n\n").expect("a header").1.to_owned()
}

fn header_of(world: &World, file: &str) -> String {
    let file = text(world.remote_file(file));
    file.split_once("\n\n").expect("a header").0.to_owned()
}

/// `board new brief b` with `args` after it, and the body on stdin.
#[track_caller]
fn new_with_body(machine: &Machine, number: u32, args: &[&str], body: &str) {
    let said = machine
        .board_with_input(
            &[&["new", "brief", "b"][..], args].concat(),
            body.as_bytes(),
        )
        .ok();
    assert!(said.ends_with(&format!("/{number}-b.md\n")), "{said}");
}

fn queue(machine: &Machine, number: u32) -> common::Ran {
    machine.board(&["queue", &number.to_string()])
}

fn park(machine: &Machine, number: u32) -> common::Ran {
    machine.board(&["park", &number.to_string()])
}

// ---- new brief ----

#[test]
fn a_new_brief_has_the_sections_to_fill_and_is_refused_until_written() {
    let world = World::with_planner();
    let a = world.a();
    a.board(&["new", "brief", "b"]).ok();
    assert_eq!(
        body_of(&world, "proj/briefs/1-b.md"),
        "# \n\n## Task\n\n## Design\n\n## Premises\n\n## Out of scope\n\n\
         ## Verification\n\n## Not doable by the worker\n"
    );
    assert!(
        queue(&a, 1)
            .failed(1)
            .starts_with("board: queue 1: the first non-blank body line")
    );
    a.board(&["new", "brief", "c", "--light"]).ok();
    assert_eq!(
        body_of(&world, "proj/briefs/2-c.md"),
        "# \n\n## Task\n\n## Design\nPlanner's notes (unreviewed hints; Task wins on disagreement):\n"
    );
    assert!(
        queue(&a, 2)
            .failed(1)
            .starts_with("board: queue 2: the first non-blank body line")
    );
    // Written by hand, as before: nothing depends on `--body`.
    a.write_body("proj/briefs/1-b.md", "", SECTIONS);
    assert_eq!(queue(&a, 1).ok(), "queued 1\n");
}

#[test]
fn written_briefs_only_need_a_title_task_and_design_for_full() {
    let world = World::new();
    let a = world.a();
    let full = "# Title\n\n## Task\nTask.\n\n## Design\nDesign.\n";
    let light = "# Title\n\n## Task\nTask.\n";
    let optional =
        "\n## Premises\n\n## Out of scope\n\n## Verification\n\n## Not doable by the worker\n";
    for (number, flags, body) in [
        (1, &["--body"][..], full.to_owned()),
        (2, &["--body"][..], format!("\n \n{full}{optional}")),
        (3, &["--light", "--body"][..], light.to_owned()),
    ] {
        new_with_body(&a, number, flags, &body);
        assert_eq!(queue(&a, number).ok(), format!("queued {number}\n"));
    }

    let mut number = 4;
    for (flags, body) in [(&["--body"][..], full), (&["--light", "--body"][..], light)] {
        for (invalid, expected) in [
            (
                body.replacen("# Title\n", "", 1),
                "first non-blank body line",
            ),
            (
                body.replacen("# Title", "# \t", 1),
                "first non-blank body line",
            ),
            (format!("intro\n{body}"), "first non-blank body line"),
            (
                body.replacen("## Task\nTask.\n", "", 1),
                "no text under ## Task",
            ),
            (
                body.replacen("Task.\n", " \t\n", 1),
                "no text under ## Task",
            ),
        ] {
            new_with_body(&a, number, flags, &invalid);
            let error = queue(&a, number).failed(1);
            assert!(error.contains(expected), "{invalid:?}: {error}");
            number += 1;
        }
    }

    for body in [light.to_owned(), full.replace("Design.\n", " \t\n")] {
        new_with_body(&a, number, &["--body"], &body);
        let error = queue(&a, number).failed(1);
        assert!(
            error.contains("no text under ## Design"),
            "{body:?}: {error}"
        );
        number += 1;
    }
}

#[test]
fn a_body_on_stdin_is_the_draft_without_the_scaffold() {
    let world = World::with_planner();
    let a = world.a();
    new_with_body(&a, 1, &["--body"], SECTIONS);
    assert_eq!(body_of(&world, "proj/briefs/1-b.md"), SECTIONS);
    assert!(!header_of(&world, "proj/briefs/1-b.md").contains("light"));
    assert_eq!(queue(&a, 1).ok(), "queued 1\n");
    // With --light the mark stays and no fixed line is added.
    new_with_body(&a, 2, &["--light", "--body"], "# Light\n\n## Task\nt\n");
    assert!(header_of(&world, "proj/briefs/2-b.md").contains("\nlight: true\n"));
    assert_eq!(
        body_of(&world, "proj/briefs/2-b.md"),
        "# Light\n\n## Task\nt\n"
    );
    assert_eq!(
        a.board(&["ls", "briefs"]).ok(),
        "1 queued b\n2 draft b  (light)\n"
    );
    assert_eq!(
        a.board_with_input(&["new", "brief", "b", "--body"], b" \n")
            .failed(2),
        "board: new brief --body: no text on stdin, which is where it is read from\n"
    );
}

/// What would cut off the sections after it is refused, by `new brief
/// --body` and `amend --replace` alike, and nothing is written; a
/// section of the planner's own is taken.
#[test]
fn a_body_that_would_cut_off_sections_is_refused() {
    let world = World::with_planner();
    let a = world.a();
    a.board(&["new", "brief", "b"]).ok();
    let before = world.remote_main();
    for (body, why) in [
        (
            "# B\n## Report\nr\n",
            "the line `## Report` outside a code fence is a section board writes itself \
             (## Report, ## Amendments, ## Questions); use another heading",
        ),
        (
            "# B\n```\n## Task\n",
            "a code fence is opened and not closed, which would make the sections after it \
             quoted text",
        ),
    ] {
        assert_eq!(
            a.board_with_input(&["new", "brief", "c", "--body"], body.as_bytes())
                .failed(1),
            format!("board: new brief c: {why}\n")
        );
        assert_eq!(
            a.board_with_input(&["amend", "1", "--replace"], body.as_bytes())
                .failed(1),
            format!("board: amend 1 --replace: {why}\n")
        );
    }
    assert_eq!(world.remote_main(), before);
    let own = format!("{SECTIONS}## Notes\nn\n```\n## Report\n```\n");
    new_with_body(&a, 2, &["--body"], &own);
    assert_eq!(body_of(&world, "proj/briefs/2-b.md"), own);
}

// ---- amend --replace ----

#[test]
fn replace_rewrites_a_draft_and_a_parked_brief_and_nothing_later() {
    let world = World::with_planner();
    let a = world.a();
    a.board(&["new", "brief", "b"]).ok();
    assert_eq!(
        a.board_with_input(&["amend", "1", "--replace"], SECTIONS.as_bytes())
            .ok(),
        "amended 1\n"
    );
    assert_eq!(body_of(&world, "proj/briefs/1-b.md"), SECTIONS);
    assert_eq!(world.remote_log()[0], "proj: amended 1");
    assert_eq!(park(&a, 1).ok(), "parked 1\n");
    let parked = "proj/briefs/parked/1-b.md";
    let header = header_of(&world, parked);
    let other = SECTIONS.replace("## Task\nt", "## Task\nt2");
    a.board_with_input(&["amend", "1", "--replace"], other.as_bytes())
        .ok();
    assert_eq!(body_of(&world, parked), other);
    assert_eq!(header_of(&world, parked), header);

    // Queued, started and filed: a record.
    new_with_body(&a, 2, &["--body"], SECTIONS);
    queue(&a, 2).ok();
    a.write("proj/briefs/3-s.md", "id: 3\nstatus: started\n\n# S\n");
    a.write("proj/briefs/done/4-f.md", "id: 4\nstatus: filed\n\n# F\n");
    a.board(&["sync"]).ok();
    let before = world.remote_main();
    for (id, status) in [("2", "queued"), ("3", "started"), ("4", "filed")] {
        assert_eq!(
            a.board_with_input(&["amend", id, "--replace"], b"# X\n")
                .failed(1),
            format!(
                "board: amend {id} --replace: it is {status}; only a draft or a parked brief \
                 is rewritten whole; a queued or later brief's amendments are a record\n"
            )
        );
    }
    assert_eq!(world.remote_main(), before);
}

// ---- drop ----

#[test]
fn drop_deletes_a_draft_and_a_parked_brief_and_nothing_else() {
    let world = World::with_planner();
    let a = world.a();
    a.board(&["new", "brief", "b"]).ok();
    new_with_body(&a, 2, &["--body"], SECTIONS);
    park(&a, 2).ok();
    a.board(&["add", "backlog", "x"]).ok();
    assert_eq!(a.board(&["drop", "1", "2", "b1"]).ok(), "dropped 1 2 b1\n");
    assert_eq!(world.remote_file("proj/briefs/1-b.md"), None);
    assert_eq!(world.remote_file("proj/briefs/parked/2-b.md"), None);
    assert_eq!(world.remote_file("proj/backlog/b1.md"), None);
    assert_eq!(world.remote_log()[0], "proj: dropped 1 2 b1");
    // A dropped number is not given again.
    a.board(&["new", "brief", "c"]).ok();
    assert!(world.remote_file("proj/briefs/3-c.md").is_some());

    new_with_body(&a, 4, &["--body"], SECTIONS);
    queue(&a, 4).ok();
    new_with_body(&a, 5, &["--body"], SECTIONS);
    a.board(&["after", "5", "3"]).ok();
    let before = world.remote_main();
    assert_eq!(
        a.board(&["drop", "4"]).failed(1),
        "board: drop 4: it is queued; only a draft or a parked brief is dropped\n"
    );
    assert_eq!(
        a.board(&["drop", "3"]).failed(1),
        "board: drop 3: brief 5 waits on it; `board after 5 <id>` or `board after 5 --none` \
         comes first\n"
    );
    assert_eq!(
        a.board(&["drop", "9"]).failed(1),
        "board: drop 9: no such brief\n"
    );
    assert_eq!(
        a.board(&["drop", "3", "--local"]).failed(2),
        "board: drop --local: another session reads a brief's status, on another machine \
         too, so run it without --local\n"
    );
    assert_eq!(world.remote_main(), before);
    assert!(world.remote_file("proj/briefs/3-c.md").is_some());
    // Dropped with the brief that waits on it, it holds nothing up.
    assert_eq!(a.board(&["drop", "3", "5"]).ok(), "dropped 3 5\n");
}

// ---- what a done or a filed talk frees ----

#[test]
fn done_and_file_name_the_briefs_that_no_longer_wait() {
    let world = World::with_planner();
    let a = world.a();
    a.board(&["add", "chore", "one", "--group", "Home"]).ok();
    a.board(&["add", "chore", "two", "--group", "Home"]).ok();
    a.board_with_input(&["add", "talk", "Which?"], b"words\n")
        .ok();
    new_with_body(&a, 1, &["--body"], SECTIONS);
    new_with_body(&a, 2, &["--body"], SECTIONS);
    new_with_body(&a, 3, &["--body"], SECTIONS);
    queue(&a, 1).ok();
    a.board(&["after", "1", "c1"]).ok();
    a.board(&["after", "2", "c1"]).ok();
    a.board(&["after", "3", "t1"]).ok();
    assert_eq!(a.board(&["done", "c2"]).ok(), "done c2\n");
    assert_eq!(
        a.board(&["done", "c1"]).ok(),
        "done c1; no longer waiting: 1 queued, 2 draft\n"
    );
    assert_eq!(
        a.board(&["file", "t1", "became 3"]).ok(),
        "filed t1; no longer waiting: 3 draft\n"
    );
    a.board_with_input(&["add", "talk", "Other"], b"words\n")
        .ok();
    assert_eq!(a.board(&["file", "t2", "dropped"]).ok(), "filed t2\n");
}
