//! Tree comparisons and private-index rollback for kept pins.

#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::BTreeSet;

use super::{CAPTURE_CONTROLS, Workspace};
use crate::error::UpstrokeError;

pub(super) struct CheckoutCapture {
    pub(super) view: Workspace,
    pub(super) tree: String,
    pub(super) footprint: Vec<Vec<u8>>,
}

pub(super) struct TreeChange {
    pub(super) path: Vec<u8>,
    pub(super) status: u8,
    pub(super) submodule: bool,
    pub(super) old_mode: Vec<u8>,
    pub(super) old_oid: Vec<u8>,
}

impl CheckoutCapture {
    pub(super) fn footprint_holds(&self, path: &[u8]) -> bool {
        self.footprint.iter().any(|way| {
            path.strip_prefix(way.as_slice())
                .is_some_and(|rest| rest.is_empty() || rest.first() == Some(&b'/'))
        })
    }
}

pub(super) fn controlled<'a>(command: &[&'a str]) -> Vec<&'a str> {
    let mut args: Vec<&'a str> = CAPTURE_CONTROLS.to_vec();
    args.extend_from_slice(command);
    args
}

pub(super) fn stopped_part_way(pin_ref: &str, detail: &str) -> UpstrokeError {
    UpstrokeError::Git {
        message: format!(
            "the discard of what `{pin_ref}` and its copy hold stopped part-way: {detail}"
        ),
    }
}

pub(super) fn rendered_paths(paths: &[Vec<u8>]) -> String {
    paths
        .iter()
        .map(|path| format!("`{}`", String::from_utf8_lossy(path)))
        .collect::<Vec<_>>()
        .join(", ")
}

impl Workspace {
    pub(super) fn leave_out(
        &self,
        capture: &CheckoutCapture,
        changes: &[TreeChange],
        paths: &[Vec<u8>],
    ) -> Result<String, UpstrokeError> {
        let mut input = Vec::new();
        for change in changes.iter().filter(|change| paths.contains(&change.path)) {
            input.extend_from_slice(&change.old_mode);
            input.push(b' ');
            input.extend_from_slice(&change.old_oid);
            input.push(b'\t');
            input.extend_from_slice(&change.path);
            input.push(0);
        }
        capture
            .view
            .git_output_with_input(&controlled(&["update-index", "-z", "--index-info"]), input)?;
        capture.view.private_tree()
    }

    pub(super) fn revert(
        &self,
        capture: &CheckoutCapture,
        head: &str,
        head_tree: &str,
        reverted: &str,
    ) -> Result<Option<String>, UpstrokeError> {
        let restored: Vec<TreeChange> = capture
            .view
            .changed_paths(head_tree, reverted)?
            .into_iter()
            .filter(|change| change.status == b'D')
            .collect();
        let target = self.tree_without(head, &restored)?;
        capture.view.git_with_private_hooks(&controlled(&[
            "read-tree",
            "-m",
            "-u",
            reverted,
            &target,
        ]))?;
        if restored.is_empty() {
            return Ok(None);
        }
        let mut entries = Vec::new();
        let mut paths = Vec::new();
        for change in &restored {
            entries.extend_from_slice(&change.old_mode);
            entries.push(b' ');
            entries.extend_from_slice(&change.old_oid);
            entries.push(b'\t');
            entries.extend_from_slice(&change.path);
            entries.push(0);
            paths.extend_from_slice(&change.path);
            paths.push(0);
        }
        capture.view.git_output_with_input(
            &controlled(&["update-index", "-z", "--index-info"]),
            entries,
        )?;
        Ok(capture
            .view
            .git_output_with_input(&controlled(&["checkout-index", "-z", "--stdin"]), paths)
            .err()
            .map(|error| error.to_string()))
    }

    fn tree_without(&self, head: &str, without: &[TreeChange]) -> Result<String, UpstrokeError> {
        let view = self.with_private_index(self.private_index_file("-tree")?);
        let built = view.tree_of(head, without);
        view.remove_private_index();
        built
    }

    fn tree_of(&self, head: &str, without: &[TreeChange]) -> Result<String, UpstrokeError> {
        self.git_output_with_private_hooks(&controlled(&["read-tree", head]))?;
        if !without.is_empty() {
            let mut paths = Vec::new();
            for change in without {
                paths.extend_from_slice(&change.path);
                paths.push(0);
            }
            self.git_output_with_input(
                &controlled(&["update-index", "--force-remove", "-z", "--stdin"]),
                paths,
            )?;
        }
        self.private_tree()
    }

    pub(super) fn check_reverted(
        &self,
        pin_ref: &str,
        head: &str,
        head_tree: &str,
        reverted: &str,
        refused: Option<String>,
    ) -> Result<(), UpstrokeError> {
        let after = self.capture_checkout(head, head_tree, false)?;
        let still = after.view.changed_paths(head_tree, &after.tree);
        let changed = after.view.changed_paths(head_tree, reverted);
        after.remove();
        let still: BTreeSet<Vec<u8>> = still?.into_iter().map(|change| change.path).collect();
        let unreverted: Vec<Vec<u8>> = changed?
            .into_iter()
            .filter(|change| !change.submodule && still.contains(&change.path))
            .map(|change| change.path)
            .collect();
        if !unreverted.is_empty() || refused.is_some() {
            return Err(stopped_part_way(
                pin_ref,
                &format!(
                    "{} not reverted{}",
                    rendered_paths(&unreverted),
                    refused
                        .map(|refusal| format!("; {refusal}"))
                        .unwrap_or_default()
                ),
            ));
        }
        let now = self.head_sha_full()?;
        if now != head {
            return Err(UpstrokeError::Git {
                message: format!(
                    "the run branch moved from {head} to {now} during the discard; what the discard removed is kept at `{pin_ref}` and its copy"
                ),
            });
        }
        Ok(())
    }

    pub(super) fn private_tree(&self) -> Result<String, UpstrokeError> {
        let tree = self
            .git_with_private_hooks(&controlled(&["write-tree"]))?
            .trim()
            .to_owned();
        self.validate_tree_oid(&tree)?;
        Ok(tree)
    }

    pub(super) fn commit_tree_oid(&self, commit: &str) -> Result<String, UpstrokeError> {
        let revision = format!("{commit}^{{tree}}");
        let tree = self
            .git(&["rev-parse", "--verify", &revision])?
            .trim()
            .to_owned();
        self.validate_tree_oid(&tree)?;
        Ok(tree)
    }

    pub(super) fn changed_paths(
        &self,
        from: &str,
        to: &str,
    ) -> Result<Vec<TreeChange>, UpstrokeError> {
        let output = self.git_output_with_private_hooks(&controlled(&[
            "diff-tree",
            "-r",
            "-z",
            "--no-renames",
            "--raw",
            "--ignore-submodules=none",
            from,
            to,
        ]))?;
        let mut fields = output
            .split(|byte| *byte == 0)
            .filter(|field| !field.is_empty());
        let mut changed = Vec::new();
        while let Some(record) = fields.next() {
            let mut parts = record
                .strip_prefix(b":")
                .unwrap_or(record)
                .split(|byte| *byte == b' ');
            let (Some(old_mode), Some(new_mode), Some(old_oid), Some(status), Some(path)) = (
                parts.next(),
                parts.next(),
                parts.next(),
                record.last().copied(),
                fields.next(),
            ) else {
                return Err(UpstrokeError::Git {
                    message: "git diff-tree returned a malformed raw record".to_owned(),
                });
            };
            changed.push(TreeChange {
                path: path.to_vec(),
                status,
                submodule: old_mode == b"160000" || new_mode == b"160000",
                old_mode: old_mode.to_vec(),
                old_oid: old_oid.to_vec(),
            });
        }
        Ok(changed)
    }
}
