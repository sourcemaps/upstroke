//! Engine ref transition funnels (`Ref.*`, INV-17) and ref inspection/lock reclamation.

// Allowlist placement: the funnel section of `effects/allowlist.toml`, which
// carries this module's review clause. `effect_site_inventory.mechanism` (2).
#![allow(clippy::disallowed_methods)]
#![forbid(clippy::disallowed_types, clippy::disallowed_macros)]

use std::ffi::OsString;
use std::fs;
use std::path::PathBuf;

use crate::error::UpstrokeError;
use crate::topology::effects::{EffectSiteId, RefSite};

use super::{
    EffectHooks, NoHooks, Primitive, REF_LOCK_READ_BOUND, RUN_REF_ROOT, Refusal, WorkspaceManager,
    funnel, read_prefix, refuse_expected_old, refuse_new,
};

impl WorkspaceManager {
    // -----------------------------------------------------------------------
    // Ref primitives (R11 / R12 / R21 / R23) — INV-17
    // -----------------------------------------------------------------------

    /// `Ref.*` creation, zero-old and `--no-deref`.
    ///
    /// `ref_rules`: "all refs direct, created zero-old with `--no-deref`, moved
    /// or deleted only expected-old; symbolic refs refused". A loose lock at an
    /// eligible name is considered for reclamation first
    /// ([`Self::reclaim_own_ref_lock`]).
    ///
    /// # Errors
    ///
    /// [`Refusal::SymbolicRef`]; [`Refusal::MalformedObjectId`] or
    /// [`Refusal::NullNew`] for `new`; or a Git error — including the zero-old
    /// failure when the ref already exists. A ref name outside `refs/`
    /// returns `UpstrokeError::Refused` before Git is consulted.
    pub fn create_ref_zero_old(
        &self,
        hooks: &mut dyn EffectHooks,
        site: RefSite,
        refname: &str,
        new: &str,
    ) -> Result<(), UpstrokeError> {
        self.refuse_symbolic(refname)?;
        refuse_new(refname, new)?;
        funnel(hooks, EffectSiteId::Ref(site), || {
            self.revalidate_acted_through(Primitive::CreateRef, None, None)?;
            self.reclaim_own_ref_lock(site, refname, Some(new))?;
            self.update_ref(&["--no-deref", refname, new, ""])
        })
    }

    /// `Ref.CompareAndSwapIntegration`: expected-old, `--no-deref`.
    ///
    /// A loose lock at an eligible name is considered for reclamation first
    /// ([`Self::reclaim_own_ref_lock`]), and a swap that followed such a
    /// reclaim is held to `packed-refs` afterwards: if the file now carries the
    /// ref at anything but `new`, a `pack-refs` committed during the reclaim
    /// and its prune may remove the loose ref the swap wrote, so the swap is
    /// refused rather than recorded and the next resume reads the ref again.
    /// A swap that reclaimed nothing held Git's lock throughout and needs no
    /// such check.
    ///
    /// The publishability re-check before the funnel waits out its registry
    /// list's pauses through `hooks` ([`Self::assert_publishable_pausing`]), as
    /// every other access of a call that takes hooks does: the topology
    /// coordinator's publication hands the swap its own hooks, so that wait
    /// answers the coordinator's messages and never sleeps on its thread
    /// (`48f2af7a:reviews/2026-10-01-pr11-follow-up-b-record.md`, §9.21, CAS-1).
    ///
    /// # Errors
    ///
    /// [`Refusal::SymbolicRef`] or [`Refusal::CheckedOutRef`];
    /// [`Refusal::MalformedObjectId`] or [`Refusal::NullNew`] for `new`;
    /// [`Refusal::MalformedObjectId`] or [`Refusal::NullExpectedOld`] for
    /// `old`; [`Refusal::RefLockNamesAnotherWrite`],
    /// [`Refusal::RefLockOnPackedRef`] or [`Refusal::RefRepackedDuringReclaim`]
    /// around a lock file; [`UpstrokeError::RegistryRefused`], or the error of
    /// a wait `hooks` ended, from the re-check's list; or a Git error when the
    /// old value does not match. A ref name outside `refs/`
    /// returns `UpstrokeError::Refused` before Git is consulted.
    pub fn compare_and_swap_ref(
        &self,
        hooks: &mut dyn EffectHooks,
        site: RefSite,
        refname: &str,
        old: &str,
        new: &str,
    ) -> Result<(), UpstrokeError> {
        self.assert_publishable_pausing(hooks, refname)?;
        refuse_new(refname, new)?;
        refuse_expected_old(refname, old)?;
        funnel(hooks, EffectSiteId::Ref(site), || {
            self.revalidate_acted_through(Primitive::CompareAndSwapRef, None, None)?;
            let reclaimed = self.reclaim_own_ref_lock(site, refname, Some(new))?;
            self.update_ref(&["--no-deref", refname, new, old])?;
            if reclaimed.is_some() {
                self.refuse_if_repacked_elsewhere(refname, new)?;
            }
            Ok(())
        })
    }

    /// `Ref.Delete*` / pin pruning: expected-old, `--no-deref`. A loose lock at
    /// an eligible name is considered for reclamation first
    /// ([`Self::reclaim_own_ref_lock`]).
    ///
    /// # Errors
    ///
    /// [`Refusal::SymbolicRef`] or a Git error when the old value does not
    /// match. A ref name outside `refs/`
    /// returns `UpstrokeError::Refused` before Git is consulted.
    pub fn delete_ref_expected_old(
        &self,
        hooks: &mut dyn EffectHooks,
        site: RefSite,
        refname: &str,
        old: &str,
    ) -> Result<(), UpstrokeError> {
        self.refuse_symbolic(refname)?;
        refuse_expected_old(refname, old)?;
        funnel(hooks, EffectSiteId::Ref(site), || {
            self.revalidate_acted_through(Primitive::DeleteRef, None, None)?;
            self.reclaim_own_ref_lock(site, refname, None)?;
            self.update_ref(&["--no-deref", "-d", refname, old])
        })
    }

    /// `assert_publishable()` of `decisions.workspace_candidates.integration_ref`
    /// — "before every prepare/CAS/recovery".
    ///
    /// # Errors
    ///
    /// [`Refusal::SymbolicRef`] or [`Refusal::CheckedOutRef`]. A ref name outside `refs/`
    /// returns `UpstrokeError::Refused` before Git is consulted.
    pub fn assert_publishable(&self, refname: &str) -> Result<(), UpstrokeError> {
        self.assert_publishable_pausing(&mut NoHooks, refname)
    }

    /// [`Self::assert_publishable`], its registry list waiting out its pauses through `hooks`
    /// ([`EffectHooks::registry_pause`]): the form the topology coordinator's
    /// own calls take (the record's §9.13).
    ///
    /// # Errors
    ///
    /// As [`Self::assert_publishable`].
    pub fn assert_publishable_pausing(
        &self,
        hooks: &mut dyn EffectHooks,
        refname: &str,
    ) -> Result<(), UpstrokeError> {
        // **Two limits of this check, neither of them closed here.** The
        // comparison is exact bytes, so on a case-insensitive filesystem with
        // the files ref backend a worktree holding another spelling of the
        // same loose ref is not seen (`SWEEP-WORKTREE-015`); and this runs
        // before its caller's funnel opens, so a checkout that happens
        // between the answer and `git update-ref` is not seen either, which
        // was reproduced on Git 2.43.0 (`SWEEP-WORKTREE-016`). Both are this
        // module's to repair, in its own sweep (queue row 11): the first
        // needs the repository's backend, the second needs the check to run
        // inside the funnel after the Before hook and a statement of what the
        // funnel then guarantees.
        self.refuse_symbolic(refname)?;
        for record in self.worktree_records_with(&mut |pause| hooks.registry_pause(pause))? {
            if record.has_checked_out(refname) {
                return Err(Refusal::CheckedOutRef {
                    refname: refname.to_owned(),
                    worktree: record.into_path(),
                }
                .into());
            }
        }
        Ok(())
    }

    /// The direct target of `refname`, or `None` when nothing is there.
    ///
    /// # Errors
    ///
    /// [`Refusal::SymbolicRef`], or a Git error. A ref name outside `refs/`
    /// returns `UpstrokeError::Refused` before Git is consulted.
    pub fn direct_ref_target(&self, refname: &str) -> Result<Option<String>, UpstrokeError> {
        self.refuse_symbolic(refname)?;
        let output = self.git(
            &self.base,
            &[
                OsString::from("show-ref"),
                OsString::from("--verify"),
                OsString::from("--"),
                OsString::from(refname),
            ],
        )?;
        if !output.status.success() {
            return Ok(None);
        }
        let line = String::from_utf8_lossy(&output.stdout);
        Ok(line
            .split_whitespace()
            .next()
            .map(std::borrow::ToOwned::to_owned))
    }

    /// Git's effective `core.ignorecase` for the managed repository: `git
    /// config --type=bool --get core.ignorecase`, run at the managed base
    /// through this manager's builder ([`Self::git`]). So every scope Git
    /// itself reads answers, in Git's own precedence and with Git's own
    /// boolean spellings:
    /// - the system and global files;
    /// - the repository's file and the files it includes;
    /// - the per-worktree file;
    /// - `GIT_CONFIG_*` and `-c`.
    ///
    /// `Some` with the value when a scope sets it. `None` when none does,
    /// which Git reads as false.
    ///
    /// Read-only: `git config --get` writes nothing, and the builder adds no
    /// effect of its own. Its one caller is the schema-4 case-fold resolver
    /// (`engine::topology::entry`, D7). That caller treats an error here as an
    /// unreadable record, which folds and says so.
    ///
    /// # Errors
    ///
    /// Anything but a clean answer, with Git's own words:
    /// - a value Git does not read as a boolean;
    /// - a configuration file Git cannot parse;
    /// - any message on the way, since then the read was not whole.
    pub fn core_ignorecase(&self) -> Result<Option<bool>, UpstrokeError> {
        let output = self.git(
            &self.base,
            &[
                OsString::from("config"),
                OsString::from("--type=bool"),
                OsString::from("--get"),
                OsString::from("core.ignorecase"),
            ],
        )?;
        let printed = String::from_utf8_lossy(&output.stdout);
        let said = String::from_utf8_lossy(&output.stderr);
        match (output.status.code(), printed.trim(), said.trim()) {
            (Some(0), "true", "") => Ok(Some(true)),
            (Some(0), "false", "") => Ok(Some(false)),
            (Some(1), "", "") => Ok(None),
            (code, printed, said) => Err(UpstrokeError::Git {
                message: format!(
                    "`git config --type=bool --get core.ignorecase` in {} ended {code:?}, \
                     printing `{printed}` and saying `{said}`",
                    self.base.display()
                ),
            }),
        }
    }

    /// Every ref under `namespace`, as `(refname, object id)`.
    ///
    /// # Errors
    ///
    /// A Git error.
    pub fn refs_under(&self, namespace: &str) -> Result<Vec<(String, String)>, UpstrokeError> {
        let output = self.git_ok(
            &self.base,
            &[
                OsString::from("for-each-ref"),
                OsString::from("--format=%(refname) %(objectname)"),
                OsString::from(namespace),
            ],
        )?;
        let listing = String::from_utf8(output).map_err(|error| UpstrokeError::Git {
            message: format!("`git for-each-ref {namespace}` returned non-UTF-8 output: {error}"),
        })?;
        Ok(listing
            .lines()
            .filter_map(|line| line.split_once(' '))
            .map(|(refname, oid)| (refname.to_owned(), oid.to_owned()))
            .collect())
    }

    /// Refuse a name outside `refs/` before Git is consulted, then a symbolic ref without touching it.
    fn refuse_symbolic(&self, refname: &str) -> Result<(), UpstrokeError> {
        if !refname.starts_with("refs/") {
            return Err(UpstrokeError::Refused {
                message: format!(
                    "ref name `{refname}` must begin with `refs/`. Pass a fully qualified ref name"
                ),
            });
        }
        let output = self.git(
            &self.base,
            &[
                OsString::from("symbolic-ref"),
                OsString::from("-q"),
                OsString::from("--"),
                OsString::from(refname),
            ],
        )?;
        if output.status.success() {
            return Err(Refusal::SymbolicRef {
                refname: refname.to_owned(),
                target: String::from_utf8_lossy(&output.stdout).trim().to_owned(),
            }
            .into());
        }
        Ok(())
    }

    /// Run-namespace prefix `RUN_REF_ROOT/<run-id>/`. The integration branch uses
    /// `refs/heads/upstroke/run-<run-id>`.
    fn run_ref_namespace(&self) -> String {
        format!("{RUN_REF_ROOT}/{}/", self.run_id)
    }

    /// Where Git's files backend keeps the lock of a loose ref under the
    /// common dir: `<common git dir>/<refname>.lock`. The name is spelt out
    /// rather than built with `with_extension`, which would replace a dot in
    /// the ref's last component.
    fn ref_lock_path(&self, refname: &str) -> PathBuf {
        self.common_git_dir.join(format!("{refname}.lock"))
    }

    /// Reclaim the `<refname>.lock` a killed engine write left, when the
    /// repository proves it is this engine's and stale; `Some(path)` names what
    /// was removed, `None` that there was nothing to reclaim.
    ///
    /// Git takes `<ref>.lock` for the whole of a ref write and removes it by
    /// the rename that publishes the ref, so a writer killed inside that window
    /// leaves the file, and every later write of the ref refuses on it until
    /// the file is gone (`PR8-CRASH-002`). The lock file records nothing about
    /// who created it, so the proof is assembled from facts this process holds
    /// or the repository records -- never from a clock, and never from a
    /// process table:
    ///
    /// 1. **No writer of this run is alive.** Every `update-ref` this manager
    ///    runs holds the run's cleanup lease for its lifetime
    ///    ([`Self::update_ref`]); a resume is refused at run-lock acquisition
    ///    while that lease is held, and this coordinator's own writes are
    ///    waited on. On Windows the coordinator's ambient kill-on-close job
    ///    ends its children with it (INV-18).
    /// 2. **The name is the run's.** It has the exact run namespace prefix, `RUN_REF_ROOT/<run-id>/`,
    ///    and no remaining component is empty, starts with a dot or contains a backslash; or an
    ///    integration create or compare-and-swap site uses the exact generated integration branch,
    ///    `refs/heads/upstroke/run-<run-id>`. For any other name the lock is left where it is, and
    ///    Git answers.
    /// 3. **The ref is not in `packed-refs`.** `git pack-refs --prune` is the
    ///    one Git command that takes another ref's lock: it packs, commits the
    ///    packed file, and only then locks each loose ref it deletes. A ref
    ///    absent from the packed file read *after* the lock was seen has no
    ///    prune over it; one present there may, and is refused
    ///    ([`Refusal::RefLockOnPackedRef`]).
    /// 4. **The lock names nothing, or exactly what this write writes.** Git
    ///    writes the new object id into the lock before the rename and nothing
    ///    into a deletion's lock; a lock naming anything else belongs to
    ///    another write and is refused ([`Refusal::RefLockNamesAnotherWrite`]).
    ///
    /// The reads are in the order written -- the lock, then the packed file --
    /// because a prune's lock can exist only after its packed entry does, so a
    /// packed file without the ref, read after the lock, rules the prune out.
    /// `packed-refs.lock` is never touched: it is the repository's, every Git
    /// process can hold it, and a wrong removal would let a concurrent
    /// pack-refs publish an empty packed file over every packed ref.
    ///
    /// # Errors
    ///
    /// [`Refusal::RefLockNamesAnotherWrite`] or [`Refusal::RefLockOnPackedRef`],
    /// or an I/O error naming the file that could not be read or removed.
    fn reclaim_own_ref_lock(
        &self,
        site: RefSite,
        refname: &str,
        new: Option<&str>,
    ) -> Result<Option<PathBuf>, UpstrokeError> {
        let namespace = self.run_ref_namespace();
        let own = refname.strip_prefix(&namespace).is_some_and(|rest| {
            rest.split('/')
                .all(|part| !part.is_empty() && !part.starts_with('.') && !part.contains('\\'))
        });
        let integration = matches!(
            site,
            RefSite::CreateIntegration | RefSite::CompareAndSwapIntegration
        );
        let branch = format!("refs/heads/upstroke/run-{}", self.run_id);
        if !(own || (integration && refname == branch)) {
            return Ok(None);
        }
        let lock = self.ref_lock_path(refname);
        let content = match read_prefix(&lock, REF_LOCK_READ_BOUND) {
            Ok(content) => content,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(source) => return Err(UpstrokeError::Io { path: lock, source }),
        };
        let named = content.strip_suffix(b"\n").unwrap_or(&content);
        let ours = named.is_empty() || new.is_some_and(|new| new.as_bytes() == named);
        if !ours {
            return Err(Refusal::RefLockNamesAnotherWrite {
                refname: refname.to_owned(),
                lock,
            }
            .into());
        }
        if self.packed_ref_value(refname)?.is_some() {
            return Err(Refusal::RefLockOnPackedRef {
                refname: refname.to_owned(),
                lock,
            }
            .into());
        }
        match fs::remove_file(&lock) {
            Ok(()) => Ok(Some(lock)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(source) => Err(UpstrokeError::Io { path: lock, source }),
        }
    }

    /// The value `packed-refs` holds for `refname`, or `None` when the file is
    /// absent or does not list it. Read as Git reads it: the header and peeled
    /// lines (`#`, `^`) are skipped and every other line is
    /// `<object id> <refname>`.
    ///
    /// # Errors
    ///
    /// An I/O error naming the packed file.
    pub(super) fn packed_ref_value(&self, refname: &str) -> Result<Option<String>, UpstrokeError> {
        let path = self.common_git_dir.join("packed-refs");
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(source) => return Err(UpstrokeError::Io { path, source }),
        };
        Ok(bytes
            .split(|byte| *byte == b'\n')
            .filter(|line| {
                line.first()
                    .is_some_and(|first| *first != b'#' && *first != b'^')
            })
            .find_map(|line| {
                let mut fields = line.splitn(2, |byte| *byte == b' ');
                let oid = fields.next()?;
                (fields.next()? == refname.as_bytes())
                    .then(|| String::from_utf8_lossy(oid).into_owned())
            }))
    }

    /// After a swap that followed a reclaimed lock: refuse if `packed-refs`
    /// now carries `refname` at anything but `new`
    /// ([`Refusal::RefRepackedDuringReclaim`]).
    pub(super) fn refuse_if_repacked_elsewhere(
        &self,
        refname: &str,
        new: &str,
    ) -> Result<(), UpstrokeError> {
        match self.packed_ref_value(refname)? {
            Some(packed) if packed != new => Err(Refusal::RefRepackedDuringReclaim {
                refname: refname.to_owned(),
                new: new.to_owned(),
                packed,
            }
            .into()),
            _ => Ok(()),
        }
    }
}
