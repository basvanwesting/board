//! The one place that spawns `git` (`clippy.toml` refuses `Command::new`
//! everywhere else), so every call gets the same clean surroundings.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs::File;
use std::io::{self, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::thread;

/// What `git rev-parse --local-env-vars` lists (git 2.56): the variables that
/// tie a git process to one repository.
///
/// Every call removes them. `board` is also started from inside git, by a
/// hook or `git rebase --exec` in some project, and git sets `GIT_DIR` and
/// `GIT_INDEX_FILE` for what it starts: inherited, they would point this
/// tool's git at that repository instead of the one named with `-C`.
///
/// Hard-coded, because asking git costs a process per command; a unit test
/// compares the list with the installed git's.
const LOCAL_ENV_VARS: [&str; 15] = [
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_CONFIG",
    "GIT_CONFIG_PARAMETERS",
    "GIT_CONFIG_COUNT",
    "GIT_OBJECT_DIRECTORY",
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_IMPLICIT_WORK_TREE",
    "GIT_GRAFT_FILE",
    "GIT_INDEX_FILE",
    "GIT_NO_REPLACE_OBJECTS",
    "GIT_REPLACE_REF_BASE",
    "GIT_PREFIX",
    "GIT_SHALLOW_FILE",
    "GIT_COMMON_DIR",
];

/// Configuration no user setting may change under the tool: its output is
/// parsed and its files are bytes.
const CONFIG: [&str; 3] = [
    "core.autocrlf=false",
    "commit.gpgsign=false",
    "color.ui=false",
];

/// For fetch and push: a connection that stalls is given up instead of
/// holding the board's lock for as long as TCP waits.
///
/// Over http only. ssh's own timeouts (`ConnectTimeout`,
/// `ServerAliveInterval`) are left to the user's ssh config: the one way to
/// pass them is a `core.sshCommand`, which takes the place of the user's
/// own and of `GIT_SSH`, the ones that pick the key for the host.
const NETWORK: [&str; 2] = ["http.lowSpeedLimit=1000", "http.lowSpeedTime=20"];

/// Why a git call gave no result. The two are kept apart because callers
/// treat them differently: a git that said no is often an answer (not a
/// repository), a git that did not run never is.
#[derive(Debug)]
pub(crate) enum Failure {
    /// git could not be started.
    NotRun(io::Error),
    /// git ran and failed; the first line of what it said.
    Said(String),
}

impl Failure {
    /// Whether a push lost a race: the remote's `main` moved after the fetch
    /// the push was built on. git tells it in two places, by the ` ! ` line
    /// [`succeeded`] keeps (`LC_ALL=C`, so the words are git's own): before
    /// sending, as not a fast-forward of what the remote advertised (`fetch
    /// first` when that tip is unknown here, `non-fast-forward` when it is
    /// known); or, when `main` moved after the advertisement, as the remote's
    /// failed ref update (`incorrect old value provided`, or `cannot lock
    /// ref`, `failed to lock` and `failed to update ref` from other servers
    /// and versions; the last is also what a full disk on the remote gives,
    /// and a bounded wait costs nothing there). A hook
    /// that declines, a dropped connection or any other refusal is not one.
    /// Rejected: `push --porcelain`, whose stdout says the same and moves the
    /// line out of stderr, the reason a refused write quotes.
    pub(crate) fn lost_race(&self) -> bool {
        match self {
            Failure::NotRun(_) => false,
            Failure::Said(line) => {
                (line.starts_with("! [rejected] ")
                    && (line.ends_with(" (fetch first)") || line.ends_with(" (non-fast-forward)")))
                    || (line.starts_with("! [remote rejected] ")
                        && (line.ends_with(" (incorrect old value provided)")
                            || line.contains(" (cannot lock ref ")
                            || line.contains(" (failed to lock ")
                            || line.ends_with(" (failed to update ref)")))
            }
        }
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Failure::NotRun(source) => write!(f, "cannot run git: {source}"),
            Failure::Said(said) => f.write_str(said),
        }
    }
}

/// A commit, tree or blob, as git prints its id.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Oid(String);

impl Oid {
    pub(crate) fn parse(stdout: &[u8]) -> Result<Oid, Failure> {
        let text = stdout.strip_suffix(b"\n").unwrap_or(stdout);
        match str::from_utf8(text) {
            Ok(hex)
                if matches!(hex.len(), 40 | 64)
                    && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) =>
            {
                Ok(Oid(hex.to_owned()))
            }
            _ => Err(Failure::Said(format!(
                "git gave `{}` where an object id was expected",
                String::from_utf8_lossy(text).escape_debug()
            ))),
        }
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Oid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// What a tree holds at a path: its mode (`100644`, `120000`, …) and object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TreeEntry {
    pub(crate) mode: String,
    pub(crate) id: Oid,
}

impl TreeEntry {
    /// A regular file with these contents.
    pub(crate) fn file(id: Oid) -> TreeEntry {
        TreeEntry {
            mode: "100644".to_owned(),
            id,
        }
    }
}

/// What a call needs beyond its arguments.
#[derive(Default, Clone, Copy)]
struct Call<'a> {
    /// Written to git's stdin; without it stdin is empty.
    input: Option<&'a [u8]>,
    /// `GIT_INDEX_FILE`: an index of the tool's own, not the clone's.
    index: Option<&'a Path>,
    /// A fetch or a push.
    network: bool,
    /// The clone's lock, as git's stdin (without `input`), and no
    /// terminal: see [`Git::fetch_holding`].
    holding: Option<&'a File>,
}

/// git, run in one directory.
pub(crate) struct Git {
    dir: PathBuf,
}

impl Git {
    pub(crate) fn at(dir: &Path) -> Git {
        Git {
            dir: dir.to_owned(),
        }
    }

    /// Starts `git <args>` in the directory and waits for it.
    fn spawn(&self, args: &[impl AsRef<OsStr>], call: Call) -> Result<Output, Failure> {
        #[expect(
            clippy::disallowed_methods,
            reason = "this is the one place that spawns git"
        )]
        let mut command = Command::new("git");
        for variable in LOCAL_ENV_VARS {
            command.env_remove(variable);
        }
        command
            // No credential or passphrase question on a terminal: the tool
            // also runs where nobody answers, and it may hold a lock then.
            .env("GIT_TERMINAL_PROMPT", "0")
            // Messages are quoted to the user and, in one place, read.
            .env("LC_ALL", "C")
            // A path is a path: a project or brief name is never a glob or
            // a pathspec magic word.
            .env("GIT_LITERAL_PATHSPECS", "1")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            // What the command reads is not git's to consume.
            .stdin(match (call.input, call.holding) {
                (Some(_), _) => Stdio::piped(),
                (None, Some(lock)) => Stdio::from(lock.try_clone().map_err(Failure::NotRun)?),
                (None, None) => Stdio::null(),
            });
        if let Some(index) = call.index {
            command.env("GIT_INDEX_FILE", index);
        }
        if call.holding.is_some() {
            without_terminal(&mut command);
        }
        for setting in CONFIG {
            command.args(["-c", setting]);
        }
        if call.network {
            for setting in NETWORK {
                command.args(["-c", setting]);
            }
        }
        command.arg("-C").arg(&self.dir).args(args);
        let mut child = command.spawn().map_err(Failure::NotRun)?;
        let Some(input) = call.input else {
            return child.wait_with_output().map_err(Failure::NotRun);
        };
        let mut stdin = child.stdin.take().expect("stdin was piped");
        // Written beside the read, so neither side waits on a full pipe.
        thread::scope(|scope| {
            let writer = scope.spawn(move || {
                // A git that stops reading has failed and says why on
                // stderr; that is the error worth reporting.
                let _ = stdin.write_all(input);
            });
            let output = child.wait_with_output().map_err(Failure::NotRun);
            let _ = writer.join();
            output
        })
    }

    /// Runs `git <args>` and gives its stdout.
    fn run(&self, args: &[&str]) -> Result<Vec<u8>, Failure> {
        self.run_with(args, Call::default())
    }

    fn run_with(&self, args: &[&str], call: Call) -> Result<Vec<u8>, Failure> {
        let output = self.spawn(args, call)?;
        succeeded(args, output)
    }

    /// Runs a `git <args>` that answers a yes/no question with its exit
    /// code: `None` when git exits with 1, its "no".
    fn ask(&self, args: &[&str]) -> Result<Option<Vec<u8>>, Failure> {
        let output = self.spawn(args, Call::default())?;
        if output.status.code() == Some(1) {
            return Ok(None);
        }
        succeeded(args, output).map(Some)
    }

    /// Runs a `git <args>` that prints one path.
    fn path(&self, args: &[&str]) -> Result<PathBuf, Failure> {
        let stdout = self.run(args)?;
        // One line; a path may hold any other byte.
        let path = stdout.strip_suffix(b"\n").unwrap_or(&stdout);
        Ok(PathBuf::from(OsString::from_vec(path.to_vec())))
    }

    /// The top directory of the work tree the directory is in.
    pub(crate) fn toplevel(&self) -> Result<PathBuf, Failure> {
        self.path(&["rev-parse", "--show-toplevel"])
    }

    pub(crate) fn git_dir(&self) -> Result<PathBuf, Failure> {
        self.path(&["rev-parse", "--absolute-git-dir"])
    }

    /// The Git directories a checkout at `self.dir` writes to: its own Git
    /// directory (`HEAD`, index) and, for a linked worktree, its common Git
    /// directory (`config`, `info/exclude`, refs, objects) when distinct.
    ///
    /// Both are returned for a linked worktree even though `own` sits under
    /// `shared`, because Codex's `workspace-write` sandbox keeps `.git`
    /// read-only unless named directly in `writable_roots`.
    pub(crate) fn git_dirs(&self) -> Result<Vec<PathBuf>, Failure> {
        let own = self.git_dir()?;
        let shared = self.path(&["rev-parse", "--path-format=absolute", "--git-common-dir"])?;
        if own == shared {
            Ok(vec![own])
        } else {
            Ok(vec![own, shared])
        }
    }

    /// Run at the checkout root. Diff untracked files individually so even
    /// a prompt preview can include them without creating a temporary index.
    pub(crate) fn pending_diff(&self) -> Result<Vec<u8>, Failure> {
        let flags = [
            "--no-ext-diff",
            "--no-textconv",
            "--src-prefix=a/",
            "--dst-prefix=b/",
        ];
        let mut tracked = vec![
            "-c",
            "diff.autoRefreshIndex=false",
            "diff",
            "--patch",
            "--no-relative",
            "--ignore-submodules=none",
        ];
        tracked.extend(flags);
        // A worktree edit can undo what is staged. Show both layers so
        // that review still sees the content a commit would publish.
        let mut staged = tracked.clone();
        staged.extend(["--cached", "HEAD", "--"]);
        tracked.push("--");
        let mut diff = Vec::new();
        append_patch(&mut diff, b"Staged changes\n\n", &self.run(&staged)?);
        append_patch(&mut diff, b"Unstaged changes\n\n", &self.run(&tracked)?);
        let untracked = self.run(&["ls-files", "-z", "--others", "--exclude-standard"])?;
        let mut args = vec!["diff", "--no-index"];
        args.extend(flags);
        args.extend(["--", "/dev/null"]);
        let mut new_files = Vec::new();
        for path in untracked
            .split(|&byte| byte == 0)
            .filter(|path| !path.is_empty())
        {
            // Git reports a nested repository as a directory, without listing
            // its files as untracked in this repository.
            if path.ends_with(b"/") {
                continue;
            }
            let mut command: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
            // In a no-index diff, a bare dash means stdin even after `--`.
            let path = if path == b"-" { b"./-" } else { path };
            command.push(OsStr::from_bytes(path));
            let output = self.spawn(&command, Call::default())?;
            if output.status.code() == Some(1) && !output.stdout.is_empty() {
                new_files.extend(output.stdout);
            } else {
                new_files.extend(succeeded(&args, output)?);
            }
        }
        append_patch(&mut diff, b"Untracked files\n\n", &new_files);
        Ok(diff)
    }

    /// The git directory of the repository the directory's work tree was
    /// added to with `git worktree add`; `None` in a work tree that is its
    /// repository's own.
    ///
    /// An added work tree has a git directory of its own (its `HEAD` and
    /// index, in `<repository>/worktrees/<name>`) beside the one it shares
    /// with every other; the repository's own has only the one. That is the
    /// difference git tells: it has no question for "is this an added work
    /// tree", and `git worktree list` gives the git directory, not the work
    /// tree, as the first one of a submodule.
    pub(crate) fn added_to(&self) -> Result<Option<PathBuf>, Failure> {
        let own = self.git_dir()?;
        let shared = self.path(&["rev-parse", "--path-format=absolute", "--git-common-dir"])?;
        Ok((own != shared).then_some(shared))
    }

    /// The ref `HEAD` points at; `None` for a detached `HEAD`.
    pub(crate) fn head_ref(&self) -> Result<Option<String>, Failure> {
        Ok(self
            .ask(&["symbolic-ref", "-q", "HEAD"])?
            .map(|stdout| String::from_utf8_lossy(&stdout).trim_end().to_owned()))
    }

    /// Whether the remote `origin` is configured.
    pub(crate) fn has_origin(&self) -> Result<bool, Failure> {
        Ok(self
            .ask(&["config", "--get", "remote.origin.url"])?
            .is_some())
    }

    /// The commit a ref names; `None` when there is none.
    pub(crate) fn commit(&self, name: &str) -> Result<Option<Oid>, Failure> {
        let name = format!("{name}^{{commit}}");
        self.ask(&["rev-parse", "-q", "--verify", "--end-of-options", &name])?
            .map(|stdout| Oid::parse(&stdout))
            .transpose()
    }

    /// Whether `ancestor` is `descendant` or one of its ancestors.
    pub(crate) fn is_ancestor(&self, ancestor: &Oid, descendant: &Oid) -> Result<bool, Failure> {
        Ok(self
            .ask(&[
                "merge-base",
                "--is-ancestor",
                ancestor.as_str(),
                descendant.as_str(),
            ])?
            .is_some())
    }

    /// `origin`'s `main` into `refs/remotes/origin/main`, forced: what the
    /// remote holds is the truth, whatever was fetched before.
    pub(crate) fn fetch(&self) -> Result<(), Failure> {
        self.fetch_with(Call {
            network: true,
            ..Call::default()
        })
    }

    /// [`Git::fetch`] for the TUI: git holds the clone's `lock` until it
    /// exits, even when this process exits first, and it cannot reach the
    /// terminal.
    ///
    /// The lock file is git's stdin: a duplicate of the descriptor, so the
    /// same open file and the same `flock`, which holds while any
    /// descriptor of it is open. git fetch reads no stdin. For a fetch the
    /// TUI does not wait for when it quits: its git still updates
    /// `origin/main`, and a write started beside it would fail its own
    /// fetch on git's ref lock and take the remote for out of reach.
    ///
    /// No terminal: `GIT_TERMINAL_PROMPT` stops only git's own questions;
    /// ssh opens the terminal itself, for an unknown host key or a key's
    /// passphrase, and under the TUI that is a question nobody sees, asked
    /// in raw mode, with the lock held until it is answered. Without a
    /// controlling terminal and with no askpass, ssh fails instead. Not
    /// `BatchMode`: only a `core.sshCommand` passes it, see [`NETWORK`].
    pub(crate) fn fetch_holding(&self, lock: &File) -> Result<(), Failure> {
        self.fetch_with(Call {
            network: true,
            holding: Some(lock),
            ..Call::default()
        })
    }

    fn fetch_with(&self, call: Call) -> Result<(), Failure> {
        self.run_with(
            &[
                "fetch",
                "-q",
                "--no-tags",
                "--no-recurse-submodules",
                "origin",
                "+refs/heads/main:refs/remotes/origin/main",
            ],
            call,
        )
        .map(drop)
    }

    /// Pushes a commit to `origin`'s `main`, as a fast-forward only.
    pub(crate) fn push(&self, commit: &Oid) -> Result<(), Failure> {
        let refspec = format!("{commit}:refs/heads/main");
        self.run_with(
            &[
                "push",
                "-q",
                "--no-signed",
                "--no-follow-tags",
                "--no-recurse-submodules",
                "origin",
                &refspec,
            ],
            Call {
                network: true,
                ..Call::default()
            },
        )
        .map(drop)
    }

    /// Moves the checked-out branch to `commit`, which has it as an
    /// ancestor. git refuses rather than overwrite a file changed in the
    /// work tree.
    pub(crate) fn fast_forward(&self, commit: &Oid) -> Result<(), Failure> {
        self.run(&[
            "merge",
            "-q",
            "--ff-only",
            "--no-autostash",
            "--no-verify-signatures",
            commit.as_str(),
        ])
        .map(drop)
    }

    /// The paths that differ between `HEAD`, the index and the work tree,
    /// untracked files one by one, relative to the top. A path that is not
    /// UTF-8 is left out: no board path is.
    pub(crate) fn changed_paths(&self) -> Result<Vec<String>, Failure> {
        let stdout = self.run(&[
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=all",
            "--no-renames",
            "--ignore-submodules=none",
        ])?;
        Ok(stdout
            .split(|b| *b == 0)
            .filter_map(|entry| entry.get(3..))
            .filter_map(|path| str::from_utf8(path).ok())
            .map(str::to_owned)
            .collect())
    }

    /// The blobs below `dir` in a commit's tree, as `(id, path)`, paths
    /// relative to the top. A symlink or a submodule holds no board file and
    /// is left out.
    pub(crate) fn files(&self, commit: &Oid, dir: &str) -> Result<Vec<(Oid, String)>, Failure> {
        Ok(self
            .ls_tree(commit, Some(&format!("{dir}/")))?
            .into_iter()
            .filter(|(_, entry)| matches!(entry.mode.as_str(), "100644" | "100755"))
            .map(|(path, entry)| (entry.id, path))
            .collect())
    }

    /// Every entry of a commit's tree but the directories: files, symlinks
    /// and submodules, by path relative to the top. A path that is not UTF-8
    /// is left out: no board path is, and the merge keeps the remote's
    /// entry for it.
    pub(crate) fn tree(&self, commit: &Oid) -> Result<BTreeMap<String, TreeEntry>, Failure> {
        Ok(self.ls_tree(commit, None)?.into_iter().collect())
    }

    fn ls_tree(
        &self,
        commit: &Oid,
        dir: Option<&str>,
    ) -> Result<Vec<(String, TreeEntry)>, Failure> {
        let mut args = vec!["ls-tree", "-r", "-z", "--full-tree", commit.as_str()];
        if let Some(dir) = dir {
            args.extend(["--", dir]);
        }
        let stdout = self.run(&args)?;
        let mut entries = Vec::new();
        for entry in stdout.split(|b| *b == 0).filter(|entry| !entry.is_empty()) {
            // `<mode> SP <type> SP <id> TAB <path>`
            let malformed = || Failure::Said("git ls-tree printed an unexpected line".to_owned());
            let tab = entry
                .iter()
                .position(|b| *b == b'\t')
                .ok_or_else(malformed)?;
            let mut fields = entry[..tab].split(|b| *b == b' ');
            let (Some(mode), Some(_kind), Some(id)) = (fields.next(), fields.next(), fields.next())
            else {
                return Err(malformed());
            };
            if let (Ok(path), Ok(mode)) = (str::from_utf8(&entry[tab + 1..]), str::from_utf8(mode))
            {
                entries.push((
                    path.to_owned(),
                    TreeEntry {
                        mode: mode.to_owned(),
                        id: Oid::parse(id)?,
                    },
                ));
            }
        }
        Ok(entries)
    }

    /// The contents of blobs, in the order asked, in one call.
    pub(crate) fn blobs(&self, ids: &[Oid]) -> Result<Vec<Vec<u8>>, Failure> {
        let names: Vec<String> = ids.iter().map(Oid::to_string).collect();
        self.cat_blobs(&names)?
            .into_iter()
            .zip(&names)
            .map(|(blob, name)| {
                blob.ok_or_else(|| Failure::Said(format!("git cat-file: {name} missing")))
            })
            .collect()
    }

    pub(crate) fn file(&self, commit: &Oid, path: &str) -> Result<Option<Vec<u8>>, Failure> {
        Ok(self
            .cat_blobs(&[format!("{commit}:{path}")])?
            .pop()
            .flatten())
    }

    /// The contents of the blobs `names` name (an id, `<commit>:<path>`), in
    /// the order asked; `None` for a name that names nothing.
    fn cat_blobs(&self, names: &[String]) -> Result<Vec<Option<Vec<u8>>>, Failure> {
        if names.is_empty() {
            return Ok(Vec::new());
        }
        let input: String = names.iter().map(|name| format!("{name}\n")).collect();
        let stdout = self.run_with(
            &["cat-file", "--batch"],
            Call {
                input: Some(input.as_bytes()),
                ..Call::default()
            },
        )?;
        // Per name: `<id> SP blob SP <size> LF <contents> LF`, or
        // `<name> SP missing LF`.
        let malformed = || Failure::Said("git cat-file printed an unexpected answer".to_owned());
        let mut rest = &stdout[..];
        let mut blobs = Vec::with_capacity(names.len());
        for name in names {
            let end = rest
                .iter()
                .position(|b| *b == b'\n')
                .ok_or_else(malformed)?;
            let head = str::from_utf8(&rest[..end]).map_err(|_| malformed())?;
            if head.strip_suffix(" missing") == Some(name.as_str()) {
                blobs.push(None);
                rest = &rest[end + 1..];
                continue;
            }
            let size: usize = match head.split(' ').collect::<Vec<_>>()[..] {
                [_, "blob", size] => size.parse().map_err(|_| malformed())?,
                _ => return Err(Failure::Said(format!("git cat-file: {head}"))),
            };
            let contents = rest.get(end + 1..end + 1 + size).ok_or_else(malformed)?;
            blobs.push(Some(contents.to_vec()));
            rest = rest.get(end + 1 + size + 1..).ok_or_else(malformed)?;
        }
        Ok(blobs)
    }

    /// The patches of every commit reachable from `commit` that touched
    /// `path`, as zero-context hunks, following the file across renames and
    /// through every side branch.
    ///
    /// `--follow` keeps the commits before a rename of the project's
    /// directory. Plain `git log -- <path>` simplifies history: an id added
    /// and removed again on a merged side branch is not in it. `--follow`
    /// turns that off too (git 2.56); `--full-history` says it on its own,
    /// so it does not hang on `--follow`.
    ///
    /// `--follow` alone misses the path's own older history when a rename
    /// recreates it: at that commit it goes on with the source path only. A
    /// project directory removed and its name used again by renaming another
    /// onto it would free the old file's ids. So the path's log without
    /// `--follow` is read too, and the two are given one after the other.
    ///
    /// The lines are parsed, so what the user's configuration or attributes
    /// could change in them is turned off: colour, a textconv driver, a
    /// signature check printed in the log, and a file taken for binary
    /// (`-diff`, `binary` or a NUL byte), whose patch would hold no lines.
    /// An external diff needs `--ext-diff` in `git log`, which no
    /// configuration sets. `--root`: the root commit's patch, whatever
    /// `log.showRoot` says.
    pub(crate) fn file_history(&self, commit: &Oid, path: &str) -> Result<Vec<u8>, Failure> {
        let log = |follow: &[&str]| {
            self.run(
                &[
                    &["log"],
                    follow,
                    &[
                        "--root",
                        "--full-history",
                        "--format=",
                        "-p",
                        "-U0",
                        "--no-color",
                        "--text",
                        "--no-textconv",
                        "--no-show-signature",
                        commit.as_str(),
                        "--",
                        path,
                    ],
                ]
                .concat(),
            )
        };
        let mut patches = log(&["--follow"])?;
        patches.extend(log(&[])?);
        Ok(patches)
    }

    /// Every path below `dir` that a commit reachable from `commit` added,
    /// relative to the top, once per add.
    ///
    /// `--full-history`: a file added and deleted on a merged side branch is
    /// in no commit of the simplified history. `--no-renames`: a file moved
    /// in (a project directory renamed) counts as added there, whatever
    /// `diff.renames` says. `--root`: the files of the root commit, whatever
    /// `log.showRoot` says.
    pub(crate) fn added_files(&self, commit: &Oid, dir: &str) -> Result<Vec<String>, Failure> {
        let stdout = self.run(&[
            "log",
            "--root",
            "--full-history",
            "--no-renames",
            "--diff-filter=A",
            "--name-only",
            "-z",
            "--format=",
            "--no-show-signature",
            commit.as_str(),
            "--",
            &format!("{dir}/"),
        ])?;
        Ok(stdout
            .split(|b| *b == 0)
            .filter(|path| !path.is_empty())
            .filter_map(|path| str::from_utf8(path).ok())
            .map(str::to_owned)
            .collect())
    }

    /// Stores a blob and gives its id. The bytes go in as they are: no
    /// line-ending or other filter applies.
    pub(crate) fn hash_object(&self, bytes: &[u8]) -> Result<Oid, Failure> {
        let stdout = self.run_with(
            &["hash-object", "-w", "--no-filters", "--stdin"],
            Call {
                input: Some(bytes),
                ..Call::default()
            },
        )?;
        Oid::parse(&stdout)
    }

    /// Fills the index file `index` with a commit's tree.
    pub(crate) fn read_tree(&self, index: &Path, commit: &Oid) -> Result<(), Failure> {
        self.run_with(
            &["read-tree", commit.as_str()],
            Call {
                index: Some(index),
                ..Call::default()
            },
        )
        .map(drop)
    }

    /// Sets paths of the index file `index` to entries; `None` removes the
    /// path.
    pub(crate) fn update_index(
        &self,
        index: &Path,
        files: &[(String, Option<TreeEntry>)],
    ) -> Result<(), Failure> {
        let mut set = Vec::new();
        let mut removed = Vec::new();
        for (path, entry) in files {
            match entry {
                Some(TreeEntry { mode, id }) => {
                    set.extend(format!("{mode} {id}\t{path}\0").into_bytes());
                }
                // Not as `--index-info` with mode 0: that line needs an
                // object id of the repository's hash length.
                None => removed.extend(format!("{path}\0").into_bytes()),
            }
        }
        for (args, input) in [
            (&["update-index", "-z", "--index-info"][..], set),
            (
                &["update-index", "-z", "--force-remove", "--stdin"][..],
                removed,
            ),
        ] {
            if !input.is_empty() {
                self.run_with(
                    args,
                    Call {
                        input: Some(&input),
                        index: Some(index),
                        ..Call::default()
                    },
                )?;
            }
        }
        Ok(())
    }

    /// Writes the index file `index` as a tree.
    pub(crate) fn write_tree(&self, index: &Path) -> Result<Oid, Failure> {
        let stdout = self.run_with(
            &["write-tree"],
            Call {
                index: Some(index),
                ..Call::default()
            },
        )?;
        Oid::parse(&stdout)
    }

    /// A commit of a tree on its parents, the first parent first; no ref
    /// moves.
    pub(crate) fn commit_tree(
        &self,
        tree: &Oid,
        parents: &[&Oid],
        message: &str,
    ) -> Result<Oid, Failure> {
        let mut args = vec!["commit-tree", tree.as_str()];
        for parent in parents {
            args.extend(["-p", parent.as_str()]);
        }
        args.extend(["-m", message]);
        let stdout = self.run(&args)?;
        Oid::parse(&stdout)
    }

    /// The best common ancestor of two commits.
    pub(crate) fn merge_base(&self, a: &Oid, b: &Oid) -> Result<Oid, Failure> {
        let stdout = self.run(&["merge-base", a.as_str(), b.as_str()])?;
        Oid::parse(&stdout)
    }

    /// How many commits `to` has that `from` has not.
    pub(crate) fn count_between(&self, from: &Oid, to: &Oid) -> Result<usize, Failure> {
        let range = format!("{from}..{to}");
        let stdout = self.run(&["rev-list", "--count", &range])?;
        String::from_utf8_lossy(&stdout)
            .trim()
            .parse()
            .map_err(|_| Failure::Said("git rev-list --count printed no number".to_owned()))
    }

    /// The messages of the commits in `range` (`HEAD`, `<a>..HEAD`), as
    /// written. `log` and not `rev-list`, which cannot separate them by NUL
    /// with `--format`. A user's settings stay out of what is parsed:
    /// `--no-show-signature` for `log.showSignature`, `--encoding` for an
    /// `i18n.logOutputEncoding` such as UTF-16, whose NUL bytes would split
    /// the messages.
    pub(crate) fn messages(&self, range: &str) -> Result<Vec<Vec<u8>>, Failure> {
        let stdout = self.run(&[
            "log",
            "-z",
            "--no-show-signature",
            "--encoding=UTF-8",
            "--format=%B",
            range,
            "--",
        ])?;
        Ok(stdout
            .split(|b| *b == 0)
            .filter(|message| !message.is_empty())
            .map(<[u8]>::to_vec)
            .collect())
    }

    /// Commits `paths` as the work tree has them, added, changed or deleted,
    /// and nothing else: whatever else is staged stays staged. No hook runs
    /// that could refuse or change the commit.
    pub(crate) fn commit_paths(&self, paths: &[String], message: &str) -> Result<(), Failure> {
        let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
        self.run(&[&["add", "-A", "--"][..], &paths].concat())?;
        // Only the paths that now differ from HEAD. A file staged as new and
        // then deleted (a write killed between its add and its commit, then
        // the file removed by hand) is in neither HEAD nor the index after
        // the add, and `commit -- <path>` refuses the whole commit for a path
        // git does not know.
        let staged = self.run(
            &[
                &[
                    "diff",
                    "--cached",
                    "--name-only",
                    "-z",
                    "--no-renames",
                    "--no-ext-diff",
                    "--",
                ][..],
                &paths,
            ]
            .concat(),
        )?;
        let paths: Vec<&str> = staged
            .split(|b| *b == 0)
            .filter(|path| !path.is_empty())
            .filter_map(|path| str::from_utf8(path).ok())
            .collect();
        if paths.is_empty() {
            return Ok(());
        }
        self.run(
            &[
                &["commit", "-q", "--no-verify", "-m", message, "--"][..],
                &paths,
            ]
            .concat(),
        )
        .map(drop)
    }

    #[cfg(test)]
    fn local_env_vars(&self) -> Result<Vec<u8>, Failure> {
        self.run(&["rev-parse", "--local-env-vars"])
    }

    #[cfg(test)]
    pub(crate) fn init_clone_and_worktree(clone: &Path, worktree: &Path) {
        std::fs::create_dir_all(clone).unwrap();
        let git = Git::at(clone);
        git.run(&["init", "-q", "-b", "main"]).unwrap();
        git.run(&[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "init",
        ])
        .unwrap();
        let wt = worktree.to_str().expect("utf-8 test path");
        git.run(&["worktree", "add", "-q", "-b", "linked", wt])
            .unwrap();
    }
}

/// Starts the command in a session of its own, so that it and what it
/// starts (ssh) have no controlling terminal, and tells ssh to ask no
/// askpass program either: a question on the desktop every minute, for a
/// fetch the TUI starts on a timer.
///
/// Only for a git nobody at the terminal waits for. A command in its own
/// session no longer gets the terminal's ctrl-c, so a CLI push would go on
/// after `board` was interrupted and had let go of the lock.
fn without_terminal(command: &mut Command) {
    unsafe extern "C" {
        // POSIX; no arguments, no memory of the caller's.
        safe fn setsid() -> std::ffi::c_int;
    }
    command.env("SSH_ASKPASS_REQUIRE", "never");
    // SAFETY: runs in the forked child before exec, where only
    // async-signal-safe calls are allowed; `setsid` is one, and nothing
    // here allocates.
    unsafe {
        command.pre_exec(|| {
            // Fails only for a process group leader, which a child just
            // forked is not.
            if setsid() == -1 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

fn append_patch(diff: &mut Vec<u8>, heading: &[u8], patch: &[u8]) {
    if !patch.is_empty() {
        diff.extend_from_slice(heading);
        diff.extend_from_slice(patch);
        diff.push(b'\n');
    }
}

/// The stdout of a git that succeeded, else the line of what it said that
/// tells why: a push names the remote first and the reason on its ` ! `
/// line, everything else leads with the reason, after any `hint:` lines.
fn succeeded(args: &[&str], output: Output) -> Result<Vec<u8>, Failure> {
    let Output {
        status,
        stdout,
        stderr,
    } = output;
    if status.success() {
        Ok(stdout)
    } else {
        let said = String::from_utf8_lossy(&stderr);
        // `hint:` lines are advice on what to type next, never the reason.
        let first_line = said
            .lines()
            .find(|line| line.starts_with(" ! "))
            .or_else(|| said.lines().find(|line| !line.starts_with("hint:")))
            .unwrap_or_default()
            .trim();
        Err(Failure::Said(if first_line.is_empty() {
            format!("git {} failed ({status})", args.join(" "))
        } else {
            first_line.to_owned()
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// git's refusals as `succeeded` keeps them: only the two of a moved
    /// `main` are a lost race.
    #[test]
    fn a_push_lost_a_race_only_when_main_moved() {
        let said = |line: &str| Failure::Said(line.to_owned());
        let sha = "a3f139b345287d3eaaedf65c219d0a836c65c9e6";
        assert!(said(&format!("! [rejected]        {sha} -> main (fetch first)")).lost_race());
        assert!(
            said(&format!(
                "! [rejected]        {sha} -> main (non-fast-forward)"
            ))
            .lost_race()
        );
        assert!(
            said(&format!(
                "! [remote rejected] {sha} -> main (incorrect old value provided)"
            ))
            .lost_race()
        );
        assert!(said("! [remote rejected] main -> main (failed to update ref)").lost_race());
        assert!(
            said(&format!(
                "! [remote rejected] main -> main (cannot lock ref 'refs/heads/main': \
                 is at {sha} but expected {sha})"
            ))
            .lost_race()
        );
        for other in [
            format!("! [remote rejected] {sha} -> main (pre-receive hook declined)"),
            format!("! [rejected]        {sha} -> main (stale info)"),
            "fatal: unable to access 'https://example.org/board-data.git/'".to_owned(),
            "error: failed to push some refs to 'origin'".to_owned(),
        ] {
            assert!(!said(&other).lost_race(), "{other}");
        }
        assert!(!Failure::NotRun(io::Error::other("gone")).lost_race());
    }

    /// A variable a newer git adds and this list lacks would be inherited by
    /// every call. One the installed git does not know yet is removed for
    /// nothing, which is fine: the list may be ahead of an older git.
    #[test]
    fn every_local_variable_of_the_installed_git_is_removed() {
        let listed = Git::at(Path::new("."))
            .local_env_vars()
            .expect("git rev-parse --local-env-vars");
        let listed = String::from_utf8(listed).unwrap();
        assert!(listed.lines().count() >= 10, "{listed}");
        for variable in listed.lines() {
            assert!(
                LOCAL_ENV_VARS.contains(&variable),
                "git clears {variable} for a new repository and LOCAL_ENV_VARS lacks it"
            );
        }
    }

    #[test]
    fn git_dirs_returns_own_in_a_clone_and_both_in_a_linked_worktree() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let clone = root.join("clone");
        let worktree = root.join("worktree");
        Git::init_clone_and_worktree(&clone, &worktree);
        let shared = clone.join(".git");
        let own = shared.join("worktrees").join("worktree");
        assert_eq!(Git::at(&clone).git_dirs().unwrap(), vec![shared.clone()]);
        assert_eq!(Git::at(&worktree).git_dirs().unwrap(), vec![own, shared]);
    }
}
