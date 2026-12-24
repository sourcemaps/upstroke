//! Answer-group funnels (`Answer.StageWrite`, `Answer.PublishRename`,
//! `Answer.Ingest`).

// Allowlist placement: the funnel section of `effects/allowlist.toml`, which
// carries this module's review clause. `effect_site_inventory.mechanism` (2).
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]
#![forbid(clippy::disallowed_macros)]

use std::fs;
use std::io::{self, Write as _};
use std::path::{Component, Path, PathBuf};

use serde::Serialize;

use crate::error::UpstrokeError;
use crate::topology::effects::{AnswerSite, EffectSiteId};

use super::{RunDirHooks, funnel};

/// The file one publisher staged its answer in, and the name it publishes to.
///
/// Only [`stage_answer`] makes one, and only [`publish_answer`] consumes it:
/// the staged file was created exclusively by this publisher, so no other
/// publisher writes it, publishes it or removes it.
#[derive(Debug)]
#[must_use = "a staged answer is published by `publish_answer`, or left as residue"]
pub struct StagedAnswer {
    pub(super) staged: PathBuf,
    pub(super) published: PathBuf,
}

impl StagedAnswer {
    /// The staged file: `answers/<qid>.json.<pid>-<ulid>.partial`.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.staged
    }
}

/// `Answer.StageWrite` — `answers/<qid>.json.<pid>-<ulid>.partial`, a file of
/// this publisher's own, created exclusively (`create_new`), so two publishers
/// of one answer never stage into the same file. Its name ends `.partial`, so
/// it is writer-owned residue that every reader ignores (readers open only
/// the exact `<qid>.json`) and no coordinator ever prunes (R21).
///
/// The bytes are exactly those [`crate::util::write_json`] writes: the pretty
/// JSON and a newline. What comes back is what [`publish_answer`] needs to find
/// the staged file.
///
/// # Errors
///
/// A link, or anything else that is not a folder, is refused where the answers
/// folder should be, and nothing is staged: an answer put there could reach
/// another run. A `..` after a link in its path is refused too. A folder that is
/// not there is an I/O error.
///
/// A serialization failure stages nothing. An I/O error creating the file
/// leaves nothing; one writing it removes the staged file, or leaves it,
/// partly written, as `.partial` residue only if that removal fails too. The
/// error is the write's, naming the staged file.
pub fn stage_answer<T: Serialize>(
    answers: &Path,
    component: &str,
    answer: &T,
    hooks: &mut dyn RunDirHooks,
) -> Result<StagedAnswer, UpstrokeError> {
    funnel(hooks, EffectSiteId::Answer(AnswerSite::StageWrite), || {
        let answers = &by_name(answers)?;
        // A folder that is not there yet fails at the open below, as an I/O error.
        own_entry(answers, fs::Metadata::is_dir)?;
        let staged = answers.join(format!(
            "{component}.json.{}-{}.partial",
            std::process::id(),
            crate::ulid::ulid()
        ));
        let json = serde_json::to_string_pretty(answer).map_err(|e| UpstrokeError::Parse {
            message: format!("serializing {}: {e}", staged.display()),
        })?;
        let io_error = |source| UpstrokeError::Io {
            path: staged.clone(),
            source,
        };
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&staged)
            .map_err(io_error)?;
        let written = file.write_all((json + "\n").as_bytes());
        drop(file);
        if let Err(source) = written {
            // Cleanup that never changes the outcome: a staged name that
            // cannot be removed stays as `.partial` residue.
            let _ = fs::remove_file(&staged);
            return Err(io_error(source));
        }
        Ok(StagedAnswer {
            staged,
            published: answers.join(format!("{component}.json")),
        })
    })
}

/// `Answer.PublishRename` — publish the staged answer create-once: the answer
/// exists for the engine from here, unless one already did.
///
/// The staged file is hard-linked to `answers/<qid>.json`, which fails if that
/// name exists, so an answer already published is never replaced; there is no
/// fallback to a replacing rename. Then, whatever the link did, the staged
/// name is removed if it can be. That removal is cleanup and never changes
/// the outcome: a staged name it cannot remove stays as `.partial` residue,
/// which every reader ignores (readers open only the exact `<qid>.json`).
///
/// - [`AnswerPublication::Published`]: this answer is at `<qid>.json`. Its
///   staged name is gone, or left as residue if it could not be removed.
/// - [`AnswerPublication::AlreadyAnswered`]: `<qid>.json` already existed and
///   is untouched; this answer is not published. Its staged name is gone, or
///   left as residue if it could not be removed.
///
/// # Errors
///
/// An I/O error linking, for any reason but an existing `<qid>.json`, means
/// the answer was **not** published: `<qid>.json` is as it was, and the
/// staged file is removed, or left as residue if that removal fails too. The
/// error is the link's, naming `<qid>.json`. A failure removing the staged
/// name is never an error.
///
/// [`AnswerPublication::Published`]: crate::interaction::AnswerPublication::Published
/// [`AnswerPublication::AlreadyAnswered`]: crate::interaction::AnswerPublication::AlreadyAnswered
pub fn publish_answer(
    staged: StagedAnswer,
    hooks: &mut dyn RunDirHooks,
) -> Result<crate::interaction::AnswerPublication, UpstrokeError> {
    use crate::interaction::AnswerPublication;
    funnel(
        hooks,
        EffectSiteId::Answer(AnswerSite::PublishRename),
        || {
            let StagedAnswer { staged, published } = staged;
            let linked = fs::hard_link(&staged, &published);
            // The staged file is this publisher's alone and no coordinator
            // prunes it, so it is removed on every path. The link already
            // decided the outcome; a removal that fails leaves `.partial`
            // residue, which no reader opens, and is not this call's error.
            let _ = fs::remove_file(&staged);
            match linked {
                Ok(()) => Ok(AnswerPublication::Published),
                Err(source) if source.kind() == io::ErrorKind::AlreadyExists => {
                    Ok(AnswerPublication::AlreadyAnswered)
                }
                Err(source) => Err(UpstrokeError::Io {
                    path: published,
                    source,
                }),
            }
        },
    )
}

/// `Answer.Ingest` — read-only observation, no effect. Reads only the run's own
/// folder and only a regular file there: an answer reached through a link can be
/// one given to another run.
///
/// Hooked all the same: the site is in the frozen inventory with
/// `is_read_only()`, and a read-only site that never calls its hooks cannot be
/// shown to have executed.
pub fn ingest_answer(
    answers: &Path,
    component: &str,
    hooks: &mut dyn RunDirHooks,
) -> Result<Option<String>, UpstrokeError> {
    funnel(hooks, EffectSiteId::Answer(AnswerSite::Ingest), || {
        let answers = &by_name(answers)?;
        let path = answers.join(format!("{component}.json"));
        if !own_entry(answers, fs::Metadata::is_dir)? || !own_entry(&path, fs::Metadata::is_file)? {
            return Ok(None);
        }
        match fs::read_to_string(&path) {
            Ok(text) => Ok(Some(text)),
            Err(source) if source.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(source) => Err(UpstrokeError::Io { path, source }),
        }
    })
}

/// Whether the folder or file `path` names is there, refusing anything of another kind than `kind`.
/// A link of that name is never followed, if `path` comes from `by_name`.
fn own_entry(path: &Path, kind: fn(&fs::Metadata) -> bool) -> Result<bool, UpstrokeError> {
    match fs::symlink_metadata(path) {
        Ok(entry) if kind(&entry) => Ok(true),
        Ok(_) => Err(UpstrokeError::Refused {
            message: format!(
                "{} is a link or not what a run keeps there, so an answer in it could be another \
                 run's; no answer was read or written. Remove it and try again",
                path.display()
            ),
        }),
        Err(source) if source.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(source) => Err(UpstrokeError::Io {
            path: path.to_path_buf(),
            source,
        }),
    }
}

/// The one path that is looked at, read and written for `given`. The system follows a link when
/// anything comes after its name, so this path has no separator or `.` at its end and no `..` after
/// a name. A `..` takes away the name before it, which is the same place unless that name is a link;
/// then it is refused, because it leads up from the folder behind the link. That leaves the last name
/// for `own_entry` to look at. A link higher up is followed.
fn by_name(given: &Path) -> Result<PathBuf, UpstrokeError> {
    let mut path = PathBuf::new();
    for part in given.components() {
        if part != Component::ParentDir || path.file_name().is_none() {
            path.push(part);
            continue;
        }
        match fs::symlink_metadata(&path) {
            Ok(entry) if entry.is_symlink() => {
                return Err(UpstrokeError::Refused {
                    message: format!(
                        "{} has `..` after the link {}, which leads up from the folder behind that \
                         link, so an answer there could be another run's; no answer was read or \
                         written. Give the path without it",
                        given.display(),
                        path.display()
                    ),
                });
            }
            Err(source) if source.kind() != io::ErrorKind::NotFound => {
                return Err(UpstrokeError::Io { path, source });
            }
            Ok(_) | Err(_) => {
                path.pop();
            }
        }
    }
    if path.as_os_str().is_empty() {
        path.push(Component::CurDir);
    }
    Ok(path)
}
