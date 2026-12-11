//! Why a command did not do what was asked, and the exit code that says so.

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// The exit codes. Agents branch on them, so each has one meaning:
///
/// | code | meaning |
/// |---|---|
/// | 0 | ok |
/// | 1 | refused by a rule, not found, or lint findings |
/// | 2 | usage, or project unresolved |
/// | 3 | remote needed and not reached |
/// | 4 | git, io, setup or harness failure |
/// | 5 | this shell may not write what the command needs: a harness state directory or the board-data clone |
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exit {
    Ok = 0,
    Refused = 1,
    Usage = 2,
    NoRemote = 3,
    Failure = 4,
    WriteRefused = 5,
}

impl From<Exit> for ExitCode {
    fn from(exit: Exit) -> ExitCode {
        ExitCode::from(exit as u8)
    }
}

/// Each variant's text is the whole message, one line, without the `board: `
/// in front.
#[derive(Debug)]
pub enum Error {
    /// A rule of the board says no, or the item is not there:
    /// `<what>: <why>`.
    Refused(String),
    /// The command line or the environment does not say what to do, or on
    /// which project's board.
    Usage(String),
    /// The write needs the remote and did not reach it, or the remote did
    /// not take the change.
    NeedsRemote(String),
    /// The machine is not set up for the board.
    Setup(String),
    /// git could not be run.
    Git(String),
    /// No harness gave the answer asked for (`board agent`).
    Harness(String),
    /// The file system refused a write the command needs: no candidate
    /// passed the state-directory check, or the board-data clone refused a
    /// write. One exit for both, as the caller's answer is the same: run the
    /// command again where it may write (talk t51, brief 131).
    WriteRefused(String),
    Io {
        /// `read`, `list`, …
        action: &'static str,
        path: PathBuf,
        source: io::Error,
    },
}

impl Error {
    pub(crate) fn harness_state(what: impl fmt::Display) -> Error {
        Error::WriteRefused(format!(
            "{what}: this shell cannot start an agent because the harness state directories are \
             read-only here; {RETRY} before falling back"
        ))
    }

    /// A write in the board-data clone that the file system refused: the
    /// path and what it said, with the retry of [`Error::harness_state`].
    pub(crate) fn clone_write(path: &Path, said: impl fmt::Display) -> Error {
        Error::WriteRefused(format!(
            "cannot write {}: {said}; this shell may not write the board-data clone; {RETRY}",
            path.display()
        ))
    }

    /// [`Error::io`] for a write in the board-data clone: a refusal by the
    /// file system is [`Error::clone_write`], any other error stays `io`.
    pub(crate) fn clone_io(action: &'static str, path: &Path, source: io::Error) -> Error {
        if refuses_write(&source) {
            Error::clone_write(path, source)
        } else {
            Error::io(action, path, source)
        }
    }

    pub(crate) fn io(action: &'static str, path: &Path, source: io::Error) -> Error {
        Error::Io {
            action,
            path: path.to_owned(),
            source,
        }
    }

    pub fn exit(&self) -> Exit {
        match self {
            Error::Refused(_) => Exit::Refused,
            Error::Usage(_) => Exit::Usage,
            Error::NeedsRemote(_) => Exit::NoRemote,
            Error::WriteRefused(_) => Exit::WriteRefused,
            Error::Setup(_) | Error::Git(_) | Error::Harness(_) | Error::Io { .. } => Exit::Failure,
        }
    }
}

/// What a sandboxed caller does on exit 5.
const RETRY: &str =
    "if sandboxed, request approval and run the same command again outside the sandbox";

/// Whether the file system refused a write: a mount that is read-only, or
/// permissions that do not allow it (a sandbox gives either).
pub(crate) fn refuses_write(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem
    )
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Refused(text)
            | Error::Usage(text)
            | Error::NeedsRemote(text)
            | Error::Setup(text)
            | Error::Git(text)
            | Error::WriteRefused(text)
            | Error::Harness(text) => f.write_str(text),
            Error::Io {
                action,
                path,
                source,
            } => write!(f, "cannot {action} {}: {source}", path.display()),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io { source, .. } => Some(source),
            Error::Refused(_)
            | Error::Usage(_)
            | Error::NeedsRemote(_)
            | Error::Setup(_)
            | Error::Git(_)
            | Error::WriteRefused(_)
            | Error::Harness(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refused_write_in_the_clone_is_exit_5_with_the_path_and_the_retry() {
        let path = Path::new("/data/.git/board.lock");
        for kind in [
            io::ErrorKind::PermissionDenied,
            io::ErrorKind::ReadOnlyFilesystem,
        ] {
            let error = Error::clone_io("open", path, io::Error::from(kind));
            assert_eq!(error.exit(), Exit::WriteRefused, "{kind:?}");
            let text = error.to_string();
            assert!(
                text.starts_with("cannot write /data/.git/board.lock: "),
                "{text}"
            );
            assert!(text.ends_with(RETRY), "{text}");
        }
        for kind in [io::ErrorKind::NotFound, io::ErrorKind::Other] {
            let error = Error::clone_io("open", path, io::Error::from(kind));
            assert_eq!(error.exit(), Exit::Failure, "{kind:?}");
        }
    }
}
