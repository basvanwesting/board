//! Parked briefs through the binary: `park` puts a finished draft in
//! `briefs/parked/`, where `run` never claims; `queue` releases one, `queue
//! --parked` all; `file --not-built` files a brief that built nothing.

mod common;

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;

use common::{Machine, World, run};

const SECTIONS: &str = "# A brief\n\n## Task\nt\n## Design\nd\n## Premises\np\n\
                        ## Out of scope\no\n## Verification\nv\n\
                        ## Not doable by the worker\nn\n";

fn text(bytes: Option<Vec<u8>>) -> String {
    String::from_utf8(bytes.expect("the file is there")).unwrap()
}

/// Brief `number`, new and written, still a draft, and synced.
#[track_caller]
fn draft(machine: &Machine, number: u32) {
    let path = machine.board(&["new", "brief", "b"]).ok();
    assert!(path.ends_with(&format!("/{number}-b.md\n")), "{path}");
    let file = format!("proj/briefs/{number}-b.md");
    machine.write_body(&file, "", SECTIONS);
    machine.board(&["sync"]).ok();
}

#[track_caller]
fn parked(machine: &Machine, number: u32, args: &[&str]) {
    draft(machine, number);
    let id = number.to_string();
    let mut command = vec!["park", &id];
    command.extend_from_slice(args);
    assert_eq!(machine.board(&command).ok(), format!("parked {number}\n"));
}

#[test]
fn legacy_worker_protocol_is_accepted_by_park_and_queue() {
    let world = World::with_worker();
    let a = world.a();
    draft(&a, 1);
    let path = "proj/briefs/1-b.md";
    let mut legacy = a.file(path).unwrap();
    legacy.extend_from_slice(b"\n## Worker protocol\nLegacy instructions.\n");
    a.write(path, &legacy);
    a.board(&["park", "1"]).ok();
    a.board(&["queue", "1"]).ok();
    assert!(text(world.remote_file(path)).ends_with("## Worker protocol\nLegacy instructions.\n"));
}

/// `run`'s claim, and the brief it claims reported, as a worker would, so
/// the next claim is not refused while it is started. Gives the claimed
/// file's name, or what `run` said.
#[track_caller]
fn take(machine: &Machine) -> String {
    let ran = machine.board(&["run"]);
    if ran.code == 0 {
        return ran.ok().trim_end().to_owned();
    }
    let number = ran.claimed().to_string();
    machine
        .board_with_input(&["report", &number], b"Done.\n")
        .ok();
    format!("{number}-b.md")
}

fn header(file: &str, key: &str) -> Option<String> {
    file.lines()
        .take_while(|line| !line.is_empty())
        .find_map(|line| line.strip_prefix(&format!("{key}: ")).map(str::to_owned))
}

#[test]
fn releasing_and_reprioritizing_briefs_preserves_planning_attribution() {
    let world = World::with_worker();
    let a = world.a();
    for (number, release) in [(1, &["queue", "1"][..]), (2, &["queue", "--parked"])] {
        parked(&a, number, &["--planner", "planner"]);
        let attribution = "\nplanner: planner\n\n";
        let path = format!("proj/briefs/{number}-b.md");
        assert!(
            text(world.remote_file(&format!("proj/briefs/parked/{number}-b.md")))
                .contains(attribution)
        );
        run(a.command().env("BOARD_AGENT", "agy-std").args(release)).ok();
        run(a.command().env("BOARD_AGENT", "agy-std").args([
            "queue",
            &number.to_string(),
            "--first",
        ]))
        .ok();
        assert!(text(world.remote_file(&path)).contains(attribution));
    }

    assert_eq!(a.claim(), 2);
    a.board_with_input(&["report", "2"], b"Done.\n").ok();
    assert_eq!(take(&a), "1-b.md");
    assert_eq!(a.board(&["lint"]).ok(), "ok\n");
}

#[test]
fn queue_and_park_validate_the_effective_planner() {
    let world = World::with_planner();
    let a = world.a();
    a.write(
        "agents.md",
        "planner claude m - deep x review\nother codex m - fast y agent\n",
    );
    for (i, verb) in ["queue", "park"].into_iter().enumerate() {
        let cases = [
            (" planner ", "", None, Ok(Some("planner"))),
            ("retired", "planner: other\n", None, Ok(Some("other"))),
            (
                "retired",
                "planner: by-hand\n",
                Some("other"),
                Ok(Some("other")),
            ),
            ("", "", None, Ok(None)),
            ("   ", "", None, Ok(None)),
            (
                "planner",
                "",
                Some("retired"),
                Err("planner `retired` is unknown"),
            ),
            ("retired", "", None, Err("planner `retired` is unknown")),
            (
                "planner",
                "planner: by-hand\n",
                None,
                Err("planner `by-hand` is unknown"),
            ),
            ("planner", "planner:\n", None, Err("planner `` is unknown")),
        ];
        for (j, (env, existing, explicit, expected)) in cases.into_iter().enumerate() {
            let number = (i * cases.len() + j + 1) as u32;
            draft(&a, number);
            let path = format!("proj/briefs/{number}-b.md");
            let file = text(a.file(&path)).replacen("\n\n", &format!("\n{existing}\n"), 1);
            if !existing.is_empty() {
                a.write(&path, &file);
            }
            let mut command = a.command();
            command
                .env("BOARD_AGENT", env)
                .args([verb, &number.to_string()]);
            if let Some(name) = explicit {
                command.args(["--planner", name]);
            }
            let ran = run(&mut command);
            let expected = match expected {
                Ok(name) => {
                    ran.ok();
                    name
                }
                Err(reason) => {
                    let error = ran.failed(1);
                    assert!(
                        error.contains(reason) && error.contains("agents.md (`board agents`)"),
                        "{error}"
                    );
                    assert_eq!(text(a.file(&path)), file);
                    continue;
                }
            };
            let path = if verb == "park" {
                format!("proj/briefs/parked/{number}-b.md")
            } else {
                path
            };
            assert_eq!(
                header(&text(world.remote_file(&path)), "planner").as_deref(),
                expected,
                "{verb} {number}"
            );
        }
    }
}

#[test]
fn minimal_parked_briefs_release_and_reprioritize_without_a_roster() {
    let world = World::new();
    let a = world.a();
    for (number, args) in [(1, &["queue", "1"][..]), (2, &["queue", "--parked"])] {
        let name = format!("{number}-b.md");
        a.write(
            &format!("proj/briefs/parked/{name}"),
            format!("id: {number}\nstatus: parked\n\n# Title\n## Task\nt\n## Design\nd\n"),
        );
        a.board(args).ok();
        a.board(&["queue", &number.to_string(), "--first"]).ok();
        assert_eq!(
            header(&text(a.file(&format!("proj/briefs/{name}"))), "planner"),
            None
        );
    }
}

#[test]
fn draft_handoff_validates_the_roster_that_will_be_published() {
    let world = World::with_planner();
    let a = world.a();
    let b = world.b();
    draft(&a, 1);
    draft(&a, 2);
    b.git(&b.data(), ["pull", "-q"]);
    b.write("agents.md", "replacement codex m - deep y review\n");
    b.commit_and_push("replace planner");
    assert!(
        a.board(&["queue", "1"])
            .failed(1)
            .contains("planner `planner` is unknown")
    );
    assert_eq!(
        a.board(&["park", "2", "--planner", "replacement"]).ok(),
        "parked 2\n"
    );
}

#[test]
fn planner_flags_are_for_drafts_and_agent_values_are_single_lines() {
    let world = World::with_planner();
    let a = world.a();
    parked(&a, 1, &[]);
    draft(&a, 2);
    a.board(&["queue", "2"]).ok();
    let before = world.remote_main();
    let flag = "--planner";
    a.board(&["queue", "--parked", flag, "codex-deep"])
        .failed(2);
    assert!(
        a.board(&["queue", "1", flag, "codex-deep"])
            .failed(1)
            .contains(flag)
    );
    assert!(
        a.board(&["queue", "2", "--first", flag, "codex-deep"])
            .failed(1)
            .contains(flag)
    );
    for (verb, flag, value) in [
        ("queue", "--planner", ""),
        ("park", "--planner", "   "),
        ("queue", "--planner", "a\nb"),
    ] {
        assert!(
            a.board(&[verb, "1", flag, value])
                .failed(2)
                .contains("invalid value")
        );
    }
    for (verb, removed) in [
        ("queue", "--plan-reviewer"),
        ("park", "--plan-reviewer"),
        ("report", "--build-reviewer"),
    ] {
        let error = a.board(&[verb, "1", removed, "reader"]).failed(2);
        assert!(
            error.contains(&format!("unexpected argument '{removed}'")),
            "{error}"
        );
    }
    for verb in ["queue", "park"] {
        for value in [OsStr::new("a\nb"), OsStr::from_bytes(b"\xff")] {
            assert!(
                run(a.command().env("BOARD_AGENT", value).args([verb, "1"]))
                    .failed(2)
                    .contains("BOARD_AGENT")
            );
        }
    }
    assert_eq!(world.remote_main(), before);
}

#[test]
fn park_moves_a_written_draft_to_the_parked_folder_in_one_commit() {
    let world = World::with_planner();
    let a = world.a();
    a.board(&["add", "chore", "Deploy"]).ok();
    draft(&a, 1);
    let before = text(world.remote_file("proj/briefs/1-b.md"));
    let commits = world.remote_log().len();
    assert_eq!(a.board(&["park", "1", "--after", "c1"]).ok(), "parked 1\n");
    assert_eq!(world.remote_log().len(), commits + 1);
    assert_eq!(world.remote_file("proj/briefs/1-b.md"), None);
    assert_eq!(
        world.remote_files("proj/briefs/parked"),
        ["proj/briefs/parked/1-b.md"]
    );
    let file = text(world.remote_file("proj/briefs/parked/1-b.md"));
    assert_eq!(header(&file, "status").as_deref(), Some("parked"));
    assert!(
        header(&file, "parked").is_some_and(|at| at.ends_with('Z')),
        "{file}"
    );
    assert_eq!(header(&file, "after").as_deref(), Some("c1"));
    // The rest byte for byte.
    let rest = |text: &str| -> Vec<String> {
        text.lines()
            .filter(|line| {
                !["status: ", "parked: ", "after: ", "planner: "]
                    .iter()
                    .any(|key| line.starts_with(key))
            })
            .map(str::to_owned)
            .collect()
    };
    assert_eq!(rest(&file), rest(&before));
}

#[test]
fn park_refuses_what_queue_refuses_and_changes_nothing() {
    let world = World::with_planner();
    let a = world.a();
    draft(&a, 1);
    a.board(&["queue", "1"]).ok();
    // Queued, it parks (see the next test): parked, it is refused.
    assert_eq!(a.board(&["park", "1"]).ok(), "parked 1\n");
    // An empty draft: no sections.
    a.board(&["new", "brief", "empty"]).ok();
    draft(&a, 3);
    let files = world.remote_blobs("proj");
    for (args, why) in [
        (
            &["park", "1"][..],
            "board: park 1: it is parked, not draft or queued\n",
        ),
        (
            &["park", "2"],
            "board: park 2: the first non-blank body line must be a non-empty # Title\n",
        ),
        (
            &["park", "3", "--after", "3"],
            "board: park 3: 3 cannot wait on itself\n",
        ),
    ] {
        assert_eq!(a.board(args).failed(1), why, "{args:?}");
    }
    let said = a.board(&["park", "3", "--after", "c9"]).failed(1);
    assert!(said.contains("c9 was never given on this board"), "{said}");
    assert_eq!(world.remote_blobs("proj"), files);
}

/// A queued brief parks again, `first:` dropped so its release does not
/// bring the old priority back; `--after` and `--tier` work as on a draft.
#[test]
fn a_queued_brief_parks_again_and_releases_without_its_first() {
    let world = World::with_planner();
    let a = world.a();
    a.board(&["add", "chore", "Deploy"]).ok();
    draft(&a, 1);
    draft(&a, 2);
    a.board(&["queue", "1", "--first"]).ok();
    a.board(&["queue", "2"]).ok();
    let queued = text(world.remote_file("proj/briefs/1-b.md"));
    assert_eq!(header(&queued, "first").as_deref(), Some("1"));
    assert_eq!(
        a.board(&["park", "1", "--after", "c1", "--tier", "deep"])
            .ok(),
        "parked 1\n"
    );
    let parked = text(world.remote_file("proj/briefs/parked/1-b.md"));
    assert_eq!(header(&parked, "status").as_deref(), Some("parked"));
    assert_eq!(header(&parked, "first"), None, "{parked}");
    assert_eq!(header(&parked, "after").as_deref(), Some("c1"));
    assert_eq!(header(&parked, "tier").as_deref(), Some("deep"));
    assert!(header(&parked, "parked").is_some(), "{parked}");
    // Released again, it comes back unmarked: no `first:` to return to.
    assert_eq!(a.board(&["queue", "1"]).ok(), "queued 1\n");
    let released = text(world.remote_file("proj/briefs/1-b.md"));
    assert_eq!(header(&released, "first"), None, "{released}");
    assert_eq!(header(&released, "status").as_deref(), Some("queued"));
}

/// A queued brief that has amendments parks, and `amend --replace` then
/// refuses it: the amendments are a record of what was decided when.
#[test]
fn a_parked_brief_with_amendments_is_not_replaced() {
    let world = World::with_planner();
    let a = world.a();
    draft(&a, 1);
    a.board(&["queue", "1"]).ok();
    assert_eq!(
        a.board_with_input(&["amend", "1"], b"later").ok(),
        "amended 1\n"
    );
    a.board(&["park", "1"]).ok();
    let before = text(world.remote_file("proj/briefs/parked/1-b.md"));
    assert_eq!(
        a.board_with_input(&["amend", "1", "--replace"], SECTIONS.as_bytes())
            .failed(1),
        "board: amend 1 --replace: it is parked with amendments; those are a record, \
         which --replace would rewrite\n"
    );
    assert_eq!(text(world.remote_file("proj/briefs/parked/1-b.md")), before);
}

#[test]
fn run_never_claims_a_parked_brief() {
    let world = World::with_worker();
    let a = world.a();
    parked(&a, 1, &[]);
    let before = world.remote_main();
    assert_eq!(take(&a), "queue empty");
    assert_eq!(world.remote_main(), before);
    draft(&a, 2);
    a.board(&["queue", "2"]).ok();
    assert_eq!(take(&a), "2-b.md");
    assert_eq!(take(&a), "queue empty");
}

#[test]
fn queue_releases_a_parked_brief_and_keeps_its_parked_line() {
    let world = World::with_worker();
    let a = world.a();
    parked(&a, 1, &[]);
    parked(&a, 2, &[]);
    draft(&a, 3);
    a.board(&["queue", "3"]).ok();
    assert_eq!(a.board(&["queue", "1"]).ok(), "queued 1\n");
    assert_eq!(world.remote_file("proj/briefs/parked/1-b.md"), None);
    let file = text(world.remote_file("proj/briefs/1-b.md"));
    assert_eq!(header(&file, "status").as_deref(), Some("queued"));
    assert!(header(&file, "parked").is_some() && header(&file, "queued").is_some());
    // --first: before 3, queued earlier.
    assert_eq!(
        a.board(&["queue", "2", "--first"]).ok(),
        "queued 2, first\n"
    );
    assert_eq!(take(&a), "2-b.md");
    // 3 and 1 by their `queued:` time, then by number: in one second, 1.
    let mut rest = [take(&a), take(&a)];
    rest.sort();
    assert_eq!(rest, ["1-b.md", "3-b.md"]);
    // --after and --tier were set at `park`: refused, nothing moved.
    a.board(&["add", "backlog", "x"]).ok();
    parked(&a, 4, &[]);
    let files = world.remote_blobs("proj");
    for args in [
        &["queue", "4", "--tier", "deep"][..],
        &["queue", "4", "--after", "b1"],
    ] {
        let said = a.board(args).failed(1);
        assert!(said.starts_with("board: queue 4: it is parked"), "{said}");
    }
    assert_eq!(world.remote_blobs("proj"), files);
}

#[test]
fn queue_parked_releases_all_in_one_commit() {
    let world = World::with_worker();
    let a = world.a();
    for number in 1..=3 {
        parked(&a, number, &[]);
    }
    draft(&a, 4);
    let commits = world.remote_log().len();
    assert_eq!(a.board(&["queue", "--parked"]).ok(), "queued 1, 2, 3\n");
    assert_eq!(world.remote_log().len(), commits + 1);
    assert_eq!(
        world.remote_files("proj/briefs/parked"),
        Vec::<String>::new()
    );
    let queued_at = |n: u32| {
        header(
            &text(world.remote_file(&format!("proj/briefs/{n}-b.md"))),
            "queued",
        )
    };
    assert_eq!(queued_at(1), queued_at(3));
    assert_eq!(take(&a), "1-b.md");
    assert_eq!(take(&a), "2-b.md");
    assert_eq!(take(&a), "3-b.md");
    assert!(text(world.remote_file("proj/briefs/4-b.md")).contains("\nstatus: draft\n"));
    // None parked: said so, no commit.
    let log = world.remote_log();
    assert_eq!(a.board(&["queue", "--parked"]).ok(), "nothing parked\n");
    assert_eq!(world.remote_log(), log);
    for args in [
        &["queue", "4", "--parked"][..],
        &["queue", "--parked", "--first"],
        &["queue", "--parked", "--tier", "deep"],
        &["queue"],
    ] {
        let said = a.board(args).failed(2);
        assert!(said.starts_with("board: "), "{args:?}: {said}");
    }
}

#[test]
fn a_parked_brief_is_out_of_the_lists_and_of_the_worker_s_commands() {
    let world = World::with_planner();
    let a = world.a();
    parked(&a, 1, &[]);
    draft(&a, 2);
    for (args, why) in [
        (
            &["amend", "1"][..],
            "board: amend 1: it is parked, not queued, started or blocked\n",
        ),
        (
            &["report", "1"],
            "board: report 1: it is parked, not started\n",
        ),
        (
            &["file", "1", "--no-commits"],
            "board: file 1: it is parked, not reported\n",
        ),
    ] {
        assert_eq!(a.board_with_input(args, b"x").failed(1), why, "{args:?}");
    }
    assert_eq!(
        a.board(&["block", "1", "why?"]).failed(1),
        "board: block 1: it is parked, not started\n"
    );
    assert_eq!(
        a.board(&["show", "1"]).ok(),
        text(a.file("proj/briefs/parked/1-b.md"))
    );
    assert_eq!(a.board(&["ls", "briefs"]).ok(), "2 draft b\n");
    assert!(!a.board(&["ls"]).ok().contains("parked"));
    assert!(!a.board(&[]).ok().contains("parked"));
    assert_eq!(
        a.board(&["ls", "briefs", "--status", "parked"]).ok(),
        "1 parked b\n"
    );
    // `after` changes its wait and nothing else.
    a.board(&["add", "chore", "Deploy"]).ok();
    let before = text(world.remote_file("proj/briefs/parked/1-b.md"));
    assert_eq!(a.board(&["after", "1", "c1"]).ok(), "1 after c1\n");
    let set = text(world.remote_file("proj/briefs/parked/1-b.md"));
    let without: String = set
        .lines()
        .filter(|line| !line.starts_with("after: "))
        .map(|line| format!("{line}\n"))
        .collect();
    assert_eq!(without, before);
    a.board(&["after", "1", "--none"]).ok();
    assert_eq!(text(world.remote_file("proj/briefs/parked/1-b.md")), before);
}

#[test]
fn a_queued_brief_waiting_on_a_parked_one_is_not_claimed() {
    let world = World::with_worker();
    let a = world.a();
    parked(&a, 1, &[]);
    draft(&a, 2);
    a.board(&["queue", "2", "--after", "1"]).ok();
    assert_eq!(take(&a), "queue empty, 1 waiting on 1");
}

#[test]
fn file_not_built_has_its_own_outcome_and_conflicts_with_no_commits() {
    let world = World::with_worker();
    let a = world.a();
    for number in [1, 2] {
        draft(&a, number);
        a.board(&["queue", &number.to_string()]).ok();
        assert_eq!(a.claim(), number);
        a.board_with_input(&["report", &number.to_string()], b"Not built: p failed.\n")
            .ok();
    }
    assert_eq!(
        a.board(&["file", "1", "--not-built"]).ok(),
        "filed 1 (not built)\n"
    );
    assert!(world.remote_file("proj/briefs/done/1-b.md").is_some());
    assert_eq!(
        a.board(&["file", "2", "--no-commits"]).ok(),
        "filed 2 (no commits)\n"
    );
    let said = a
        .board(&["file", "2", "--no-commits", "--not-built"])
        .failed(2);
    assert!(said.starts_with("board: "), "{said}");
}

#[test]
fn lint_goes_by_the_place_of_a_parked_brief() {
    let world = World::with_planner();
    let a = world.a();
    a.write(
        "proj/briefs/parked/1-x.md",
        format!("id: 1\nstatus: draft\n\n{SECTIONS}"),
    );
    a.write(
        "proj/briefs/2-y.md",
        format!("id: 2\nstatus: parked\n\n{SECTIONS}"),
    );
    a.write("proj/briefs/parked/3-z.md", "id: 3\nstatus: parked\n");
    a.write("proj/briefs/done/3-z.md", "id: 3\nstatus: filed\n");
    a.write("proj/briefs/parked/notes.md", "not a brief\n");
    assert_eq!(
        a.board(&["ls", "briefs", "--status", "parked"]).ok(),
        "1 parked x\n3 parked z\n"
    );
    assert_eq!(
        a.board(&["lint"]).out(1),
        "proj/briefs/2-y.md: unknown status `parked`; a brief outside briefs/parked/ and \
         briefs/done/ is draft, queued, started, blocked or reported\n\
         proj/briefs/done/3-z.md: duplicate brief number 3, also proj/briefs/parked/3-z.md; \
         give one of the two another number\n\
         proj/briefs/parked/notes.md: not named as the board names its files \
         (briefs/[parked/|done/]<number>-<slug>.md, chores/c<id>.md, backlog/b<id>.md, talks/[done/]t<id>.md), so it \
         is not synced\n"
    );
}

/// A brief parked on one clone and edited by hand on the other: one file
/// for its number after both sync; the clone whose version lost keeps a
/// copy, as for a brief filed on one side and changed on the other.
#[test]
fn a_park_met_by_a_hand_edit_on_the_other_clone_keeps_one_file() {
    let world = World::with_planner();
    let a = world.a();
    draft(&a, 1);
    let b = world.b();
    b.board(&["sync"]).ok();
    a.board(&["park", "1"]).ok();
    let file = "proj/briefs/1-b.md";
    let edited = text(b.file(file)).replace("## Task\nt\n", "## Task\nt, edited\n");
    b.write(file, edited);
    let ran = b.board(&["sync"]);
    assert_eq!(ran.code, 0, "{ran:?}");
    a.board(&["sync"]).ok();
    for machine in [&a, &b] {
        let briefs: Vec<String> = ["proj/briefs/1-b.md", "proj/briefs/parked/1-b.md"]
            .into_iter()
            .filter(|path| machine.file(path).is_some())
            .map(str::to_owned)
            .collect();
        assert_eq!(briefs, ["proj/briefs/parked/1-b.md"]);
    }
    assert!(ran.stderr.contains("board: conflict: brief 1"), "{ran:?}");
    assert!(b.file("proj/briefs/1-b.md.local").is_some());
    assert!(
        b.board(&["lint"])
            .out(1)
            .contains("unmerged local version of brief 1")
    );
}

/// The place decides the release too: a file placed in `briefs/parked/` by
/// hand with another `status:` is queued from it; one with an empty
/// section is refused, at `queue <id>` and for the whole of `queue
/// --parked`, which then releases none.
#[test]
fn a_release_goes_by_the_place_and_asks_for_a_written_brief() {
    let world = World::with_planner();
    let a = world.a();
    a.write(
        "proj/briefs/parked/1-x.md",
        format!("id: 1\nstatus: queued\n\n{SECTIONS}"),
    );
    a.write("proj/briefs/parked/2-y.md", "id: 2\n\n# no sections\n");
    a.board(&["sync"]).ok();
    assert_eq!(a.board(&["queue", "1"]).ok(), "queued 1\n");
    assert!(text(world.remote_file("proj/briefs/1-x.md")).contains("\nstatus: queued\n"));
    let files = world.remote_blobs("proj");
    let said = a.board(&["queue", "2"]).failed(1);
    assert!(
        said.starts_with("board: queue 2: no text under ## Task"),
        "{said}"
    );
    a.write(
        "proj/briefs/parked/3-z.md",
        format!("id: 3\nstatus: parked\n\n{SECTIONS}"),
    );
    a.board(&["sync"]).ok();
    let files_with_3 = world.remote_blobs("proj");
    assert_ne!(files, files_with_3);
    let said = a.board(&["queue", "--parked"]).failed(1);
    assert!(
        said.starts_with("board: queue --parked: 2: no text under"),
        "{said}"
    );
    assert_eq!(world.remote_blobs("proj"), files_with_3);
}

/// Released on one clone while the other edits it by hand in
/// `briefs/parked/`: the remote's stands, and the other clone keeps its
/// edit as a copy, which lint names.
#[test]
fn a_release_met_by_a_hand_edit_of_the_parked_file_keeps_a_copy() {
    let world = World::with_planner();
    let a = world.a();
    parked(&a, 1, &[]);
    let b = world.b();
    b.board(&["sync"]).ok();
    a.board(&["queue", "1"]).ok();
    let file = "proj/briefs/parked/1-b.md";
    let edited = text(b.file(file)).replace("## Task\nt\n", "## Task\nt, edited\n");
    b.write(file, edited);
    let ran = b.board(&["sync"]);
    assert_eq!(ran.code, 0, "{ran:?}");
    assert!(ran.stderr.contains("board: conflict: brief 1"), "{ran:?}");
    assert_eq!(b.file(file), None);
    assert!(text(b.file("proj/briefs/1-b.md")).contains("\nstatus: queued\n"));
    assert!(b.file("proj/briefs/parked/1-b.md.local").is_some());
    assert!(
        b.board(&["lint"])
            .out(1)
            .contains("unmerged local version of brief 1")
    );
}
