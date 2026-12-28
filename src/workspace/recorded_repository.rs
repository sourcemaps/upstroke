//! The repositories of their own that a commit records.

#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::Workspace;
use crate::error::UpstrokeError;

/// How an entry that is a repository of its own (a gitlink) starts in `git ls-tree`'s listing.
const GITLINK: &[u8] = b"160000 ";

impl Workspace {
    /// The path of the first entry in the tree of `commit` that is a Git repository of its own, a
    /// submodule, or `None`. Bytes of the path that are not UTF-8 are replaced.
    ///
    /// # Errors
    ///
    /// Git cannot list the tree.
    pub(crate) fn recorded_repository(
        &self,
        commit: &str,
    ) -> Result<Option<String>, UpstrokeError> {
        let entries = self.git_output(&["ls-tree", "-r", "-z", "--full-tree", commit])?;
        let mut links = entries
            .split(|byte| *byte == 0)
            .filter_map(|entry| entry.strip_prefix(GITLINK));
        Ok(links.next().map(|link| {
            let path = link.splitn(2, |byte| *byte == b'\t').last();
            String::from_utf8_lossy(path.unwrap_or(link)).into_owned()
        }))
    }
}
