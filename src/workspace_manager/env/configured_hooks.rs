//! The switches that keep configured hooks from running, for a Git command
//! another module of the crate builds. The names are read by a command of the
//! parent's parent, [`configured_names`]; nothing here starts one itself.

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
/// switches. On 2.54 only the names count, so two kinds of hook still run
/// there: one the configuration gains between the read and the command, and
/// one that only the configuration of a worktree names while `git worktree
/// add` is making that worktree, through a conditional include for instance.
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
