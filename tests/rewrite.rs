//! `board migrate-briefs`, the one-off rewrite of stored briefs to the
//! header names of talks t58 and t59 (`agent:` → `builder:`, `reviewer:` →
//! `build-reviewer:`, `worker:` → `tier:`) and the header's one order,
//! through the binary, on a clone with two projects an older binary wrote.

mod common;

use common::World;

const T: &str = "2026-12-12T08:42:05Z";

/// The briefs as an older binary left them, path below the project, with
/// what the command makes of them.
fn fixtures() -> Vec<(&'static str, String, String)> {
    vec![
        // Brief 141's header as the owner quoted it in talk t58.
        (
            "briefs/done/141-old.md",
            "id: 141\nstatus: filed\nbase: 315f7318750a3ca56e2c0a6a62876e613f18700e\n\
             worker: fast\ncreated: 2026-12-12T08:42:05Z\nplanner: claude-deep\n\
             plan-reviewer: codex-deep\nqueued: 2026-12-12T08:43:00Z\n\
             started: 2026-12-12T08:43:08Z\nagent: agy-fast\n\
             run: 71ebfe13-d45c-48c8-9f93-2afdc2a94eef\nreviewer: codex-fast\n\
             reported: 2026-12-12T08:46:03Z\nfiled: 2026-12-12T08:46:18Z\n\n# Old\n\n## Task\nt\n"
                .to_owned(),
            "id: 141\nstatus: filed\nbase: 315f7318750a3ca56e2c0a6a62876e613f18700e\n\
             tier: fast\ncreated: 2026-12-12T08:42:05Z\nqueued: 2026-12-12T08:43:00Z\n\
             started: 2026-12-12T08:43:08Z\nreported: 2026-12-12T08:46:03Z\n\
             filed: 2026-12-12T08:46:18Z\nplanner: claude-deep\nplan-reviewer: codex-deep\n\
             builder: agy-fast\nbuild-reviewer: codex-fast\n\
             run: 71ebfe13-d45c-48c8-9f93-2afdc2a94eef\n\n# Old\n\n## Task\nt\n"
                .to_owned(),
        ),
        // A body that quotes the old lines keeps them.
        (
            "briefs/2-quote.md",
            format!(
                "id: 2\nstatus: draft\nbase: abc\nworker: deep\ncreated: {T}\nplanner: p\n\
                 reviewer: r\n\n# Quote\n\n## Task\nid: 141\nworker: fast\nagent: agy-fast\n\
                 reviewer: codex-fast\n"
            ),
            format!(
                "id: 2\nstatus: draft\nbase: abc\ntier: deep\ncreated: {T}\nplanner: p\n\
                 build-reviewer: r\n\n# Quote\n\n## Task\nid: 141\nworker: fast\n\
                 agent: agy-fast\nreviewer: codex-fast\n"
            ),
        ),
        // A light draft with no old key, `base:` before `light:`.
        (
            "briefs/3-light.md",
            format!("id: 3\nstatus: draft\nbase: abc\nlight: true\ncreated: {T}\n\n# Light\n"),
            format!("id: 3\nstatus: draft\nlight: true\nbase: abc\ncreated: {T}\n\n# Light\n"),
        ),
        // Two keys board does not know, `zeta` before `alpha`; a value's
        // spacing is kept.
        (
            "briefs/parked/4-unknown.md",
            format!(
                "id: 4\nzeta: z\nstatus: parked\nagent:  spaced  \nalpha: a\nbase: abc\n\
                 created: {T}\nparked: {T}\n\n# Unknown\n"
            ),
            format!(
                "id: 4\nstatus: parked\nbase: abc\ncreated: {T}\nparked: {T}\n\
                 builder:  spaced  \nzeta: z\nalpha: a\n\n# Unknown\n"
            ),
        ),
    ]
}

fn remote(world: &World, path: &str) -> String {
    String::from_utf8(world.remote_file(path).expect("on the remote")).unwrap()
}

#[test]
fn migrate_briefs_rewrites_every_project_in_one_commit_once() {
    let world = World::new();
    let a = world.a();
    for project in ["proj", "shop"] {
        for (path, old, _) in fixtures() {
            a.write(&format!("{project}/{path}"), old);
        }
    }
    a.commit_and_push("an older binary's briefs");
    let before = world.remote_main();

    // From the clone's root: it is no project's command.
    let ran = a.board_in(&a.data(), &["migrate-briefs"]);
    assert_eq!(
        (ran.code, ran.stdout.as_slice(), ran.stderr.as_str()),
        (0, &b"rewrote 8 briefs\n"[..], ""),
        "{ran:?}"
    );
    let after = world.remote_main();
    let count = world.git_output(
        &world.remote(),
        ["rev-list", "--count", &format!("{before}..{after}")],
    );
    assert_eq!(count.stdout, b"1\n");
    assert_eq!(world.remote_log()[0], "board: rewrote 8 briefs");
    for project in ["proj", "shop"] {
        for (path, _, new) in fixtures() {
            assert_eq!(remote(&world, &format!("{project}/{path}")), new, "{path}");
        }
    }

    // A second run finds nothing to do and makes no commit.
    let again = a.board(&["migrate-briefs"]);
    assert_eq!(again.ok(), "rewrote 0 briefs\n");
    assert_eq!(world.remote_main(), after);
}

#[test]
fn a_brief_with_an_old_name_beside_its_new_one_stops_migrate_briefs() {
    let world = World::new();
    let a = world.a();
    for (path, old, _) in fixtures() {
        a.write(&format!("proj/{path}"), old);
    }
    let both = format!(
        "id: 5\nstatus: reported\nbase: abc\nagent: a1\nbuilder: b1\ncreated: {T}\n\
         reported: {T}\n\n# Both\n"
    );
    a.write("shop/briefs/5-both.md", &both);
    a.commit_and_push("an older binary's briefs");
    let before = world.remote_main();

    let ran = a.board(&["migrate-briefs"]);
    assert_eq!(ran.code, 1, "{ran:?}");
    assert!(
        ran.stderr
            .contains("shop/briefs/5-both.md: both `agent:` and `builder:`"),
        "{ran:?}"
    );
    assert_eq!(world.remote_main(), before);
    assert_eq!(a.main(), before);
    assert_eq!(a.status(), "");
    for (path, old, _) in fixtures() {
        assert_eq!(remote(&world, &format!("proj/{path}")), old);
    }
    assert_eq!(remote(&world, "shop/briefs/5-both.md"), both);
}

/// A conflict left by a hand edit not committed yet stops the command
/// before its write: nothing is committed or pushed.
#[test]
fn an_uncommitted_conflict_stops_migrate_briefs_before_any_commit() {
    let world = World::new();
    let a = world.a();
    for (path, old, _) in fixtures() {
        a.write(&format!("proj/{path}"), old);
    }
    a.commit_and_push("an older binary's briefs");
    let before = world.remote_main();
    let both = format!(
        "id: 5\nstatus: draft\nbase: abc\nworker: fast\ntier: deep\ncreated: {T}\n\n# Both\n"
    );
    a.write("proj/briefs/5-both.md", &both);

    let ran = a.board(&["migrate-briefs"]);
    assert_eq!(ran.code, 1, "{ran:?}");
    assert!(
        ran.stderr
            .contains("proj/briefs/5-both.md: both `worker:` and `tier:`"),
        "{ran:?}"
    );
    assert_eq!(world.remote_main(), before);
    assert_eq!(a.main(), before);
    assert_eq!(world.remote_file("proj/briefs/5-both.md"), None);
}

/// A conflict that only the remote has stops the command before its write
/// too: the clone's hand edit stays unpublished.
#[test]
fn a_conflict_only_the_remote_has_stops_migrate_briefs_before_any_commit() {
    let world = World::new();
    let a = world.a();
    let b = world.b();
    b.write(
        "proj/briefs/5-both.md",
        format!(
            "id: 5\nstatus: draft\nbase: abc\nworker: fast\ntier: deep\ncreated: {T}\n\n# Both\n"
        ),
    );
    b.commit_and_push("another machine's brief");
    let before = world.remote_main();
    a.write(
        "proj/chores/c1.md",
        format!("id: c1\ngroup: G\ncreated: {T}\n\n# Mine\n"),
    );
    let main = a.main();

    let ran = a.board(&["migrate-briefs"]);
    assert_eq!(ran.code, 1, "{ran:?}");
    assert!(
        ran.stderr
            .contains("proj/briefs/5-both.md: both `worker:` and `tier:`"),
        "{ran:?}"
    );
    assert_eq!(world.remote_main(), before);
    assert_eq!(a.main(), main);
    assert_eq!(world.remote_file("proj/chores/c1.md"), None);
}
