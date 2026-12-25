//! What another module of the crate asks of the names Git's configuration
//! gives: the switches that keep configured hooks from running in a command it
//! builds, and whether a filter has a given name. The names are read by a
//! command of the parent's parent, [`configured_names`]; nothing here starts
//! one itself.

#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::ffi::OsString;
use std::path::Path;

use crate::error::UpstrokeError;
use crate::workspace_manager::{ReadAt, configured_names, configured_program_switches};

/// The `-c` switches that keep the hooks Git's configuration names from
/// running in one command in `directory`, each `-c` and each assignment an
/// argument of its own: the five events of
/// [`HOOK_EVENTS_SWITCHED_OFF`](super::HOOK_EVENTS_SWITCHED_OFF), and then each
/// hook the configuration names there by its name.
///
/// The names are read by this call, with the Git context a command in
/// `directory` has: that of the managed base with no `checkout`, and that of a
/// work tree made from `checkout` with one. The answer is good for the next
/// command alone, because the configuration can change between two.
///
/// From Git 2.55 on, no configured hook runs for a command with these
/// switches, nor for a Git it starts: every builder of the engine also sets
/// `core.unsetEnvVars`, so that Git for Windows hands them on. On 2.54 only
/// the names count, so two kinds of hook still run there: one the
/// configuration gains between the read and the command, and one that only
/// the configuration of a worktree names while `git worktree add` is making
/// that worktree, through a conditional include for instance.
///
/// # Errors
///
/// The read's own Git error, and [`UpstrokeError::Refused`] naming the key for
/// a hook whose name no switch can carry
/// ([`configured_program_switches`]): one with an equals sign, on every
/// version of Git, and also when the user has switched that hook off.
pub(crate) fn configured_hook_switches(
    directory: &Path,
    checkout: Option<&Path>,
) -> Result<Vec<OsString>, UpstrokeError> {
    let at = checkout.map_or(ReadAt::Base, |checkout| ReadAt::WorkTree { checkout });
    configured_program_switches(&configured_names(at, directory)?, &["hook"])
}

/// Whether the configuration Git reads in `directory` names a filter called
/// `name`: a key `filter.<name>.<variable>`, whatever the variable. The names
/// are read by this call, with the Git context [`configured_hook_switches`]
/// describes.
///
/// # Errors
///
/// The read's own Git error.
pub(crate) fn configuration_names_filter(
    directory: &Path,
    checkout: Option<&Path>,
    name: &str,
) -> Result<bool, UpstrokeError> {
    let at = checkout.map_or(ReadAt::Base, |checkout| ReadAt::WorkTree { checkout });
    let names = configured_names(at, directory)?;
    Ok(names.split(|byte| *byte == 0).any(|key| {
        key.strip_prefix(b"filter.")
            .and_then(|rest| rest.strip_prefix(name.as_bytes()))
            .and_then(|rest| rest.strip_prefix(b"."))
            .is_some_and(|variable| !variable.contains(&b'.'))
    }))
}
