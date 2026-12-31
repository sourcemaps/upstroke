#!/usr/bin/env bash
# Documentation and workflow-trigger claims that go stale silently, checked
# against the tree rather than against a hard-coded copy of it.
#
# THE CLAIMS THIS GATE ENFORCES -- exactly these, nothing else is in its scope:
#
#   C1  CLAUDE.md and CONTRIBUTING.md exist. Every repository path either names
#       in backticks exists at this head, or EACH occurrence is qualified within
#       its own window -- three lines before to four after, CLAMPED TO THE
#       OCCURRENCE'S OWN PARAGRAPH -- by one of the marker phrases below. A
#       paragraph ends at a line holding nothing but whitespace, the carriage
#       return included, so the line-ending convention a document is checked out
#       with never decides where its paragraphs end.
#       Qualification is syntactic within that paragraph: the gate checks that a
#       phrase is present in it, not what the phrase refers to, so a qualifier
#       still excuses every missing citation written beside it. What it can no
#       longer do is reach across a blank line into prose about something else.
#       And CLAUDE.md does not carry a sentence matching
#       /CONTRIBUTING\.md.{0,40}(omits|is stale|does not (carry|include))/ while
#       CONTRIBUTING.md carries `--all-features` -- the stale cross-document
#       claim PR #20's review had to catch by hand.
#   C2  ci.yml's msrv job selects exactly one toolchain, and it is Cargo.toml's
#       rust-version or a patch release of it.
#   C3  CLAUDE.md's gate-count claim equals the tree, and the set of test-*.sh
#       files in .github/scripts EQUALS the set invoked by `lint` AND the set
#       invoked by `findings-gates`, both directions. An invocation from any
#       other job does not count.
#   C4  The workflow trigger and concurrency contract is EXACTLY the value
#       written below, which restates what MAINTAINING.md's Repository rules
#       say but is NOT compared with that file -- C4 reads no document here,
#       so a change to the prose alone passes it, and the two move together by
#       review, not by machine: ci.yml triggers on push, pull_request (with
#       activity types [opened, synchronize, reopened], intentionally omitting
#       `edited`) and merge_group, pr-policy.yml on pull_request and
#       merge_group with top-level concurrency `cancel-in-progress: false` (so
#       back-to-back edited + ready_for_review runs queue instead of cancelling),
#       each with the branch list [master] and nothing else, and
#       merge_group with the activity type [checks_requested] only. The two
#       attestation workflows that record once pinned were retired with the App
#       check (decisions/2026-08-23-retire-app-attestation.md); there is no
#       privileged workflow left to pin.
#   C5  No tracked path exists under reviews/findings/ or docs/internals/, and
#       no Rust source file under src/ carries a retired `//! Extended notes:`
#       pointer. The finding ledger moved to findings/ on 2026-09-12 (pull
#       request #276) and docs/internals/ was retired on 2026-12-15; git tracks
#       files rather than directories, so a branch cut before either retirement
#       merges with no conflict and recreates the retired directory.
#       The prefixes are matched case-sensitively and with trailing slashes, so
#       reviews/FINDINGS.md, the closed ledger that differs from the moved
#       directory only in case, never matches. AND THE LISTING MUST BOTH
#       SUCCEED AND BE READ TO ITS END: where `git ls-files` cannot answer, or
#       where its answer is not consumed whole, this check reports a failure and
#       never a pass, because an index that was not read is an UNCHECKED prefix
#       and not an empty one.
#   C6  .github/scripts/classify-ci-paths.sh exists, is executable, and passes
#       its isolated fixture suite (pure finding add/mod/del, modified-only core
#       docs including findings/README.md, findings/PROCESS.md, MAINTAINING.md,
#       standards/ and non-Rust-compiled design/ docs, and regular scripts/ +
#       .github/scripts/ edits taking mode=findings_only on pull_request;
#       merge_group/push, empty diff, core-doc deletions, Rust-compiled docs
#       README.md and design/15|25|27 (including case variants), fixtures/*,
#       classify-ci-paths.sh self-edits, workflows, Windows reserved names,
#       nested subdirectories, mixed/rename/symlink/executable-markdown,
#       criss-cross merge bases, synthetic merge sneaky/moved-base/mismatched
#       HEAD forcing mode=full; and invalid/missing SHA refusal).
#   C7  Fast-path mirrors of Rust doc checks: MAINTAINING.md exists, carries
#       each backticked canonical category token (`crash-consistency`,
#       `security-trust`, `docs-contract`), and carries none of the stale
#       underscore spellings (`crash_consistency`, `security_trust`,
#       `docs_contract`) -- mirroring src/export.rs:review_finding_ledger_uses_
#       canonical_category_tokens -- and standards/02_standards_automated_
#       baseline.md exists (mirroring src/effects/tests.rs).
#
# WITHDRAWN, DELIBERATELY (round 5 of this file's review): this gate makes NO
# prose-vs-workflow claim about which cargo commands CI runs or which commands
# the documents list (the workflow's cargo steps and job conditions are pinned
# structurally by `src/effects/tests.rs`, while C6 exercises the standalone
# path classifier script). Four review rounds showed that prose surface to be
# open-ended for a text checker -- a command can be present and skipped
# (`if: false`), a document can be missing, an example can contain the string --
# and the release gates are not enforced by prose in the first place: at the time
# the trusted attestation workflow reran them from its own default-branch
# definition on every dispatch (retired since, see C4), and the reviewer reads
# both the documents and ci.yml. The mutations that demonstrated
# the withdrawn claims are kept by name as history, not as kills:
# MUT-TEMPLATE-MSRV-REMOVED, MUT-CI-CLIPPY-ALL-FEATURES-REMOVED,
# MUT-CI-MSRV-TOOLCHAIN-DRIFT's document half, MUT-CI-CARGO-TEST-STEP-DELETED,
# MUT-CLAUDE-TEST-SCOPE-NARROWED, MUT-CI-CARGO-TEST-STEP-SKIPPED and
# MUT-TEMPLATE-DELETED.
#
# EVERY CHECK THAT REMAINS IS AN EQUALITY OR AN EXACT PIN. A presence test -- a
# substring, a one-way subset, a forbidden value standing in for a required one,
# a flag per path instead of per occurrence -- is how every earlier version of
# this file was killed, and each fix below names the mutation it exists to kill:
#   round 1: MUT-CI-PR-BRANCH-MASKED (whole-file grep),
#            MUT-ROOT-PATH-MISSPELLED (path regex blind to root files),
#            MUT-GATE-COUNT-STALE (a count nobody checked);
#   round 2: MUT-INVALIDATOR-MASTER-REMOVED (forbidding a value is not pinning
#            one), MUT-CI-MSRV-TOOLCHAIN-DRIFT (toolchain never compared),
#            MUT-CI-BASH-GATE-OMITTED (files counted, invocations not);
#   round 3: MUT-MASTER-TRIGGERS-REMOVED (integration branch present, master
#            not required), MUT-FORWARD-PATH-REUSED-AS-CURRENT (one qualified
#            occurrence marked the path for all of them);
#   round 4: MUT-CONTRIBUTING-DELETED (a required document treated as optional);
#   round 6: MUT-C5-PRODUCER-FAILS-OPEN (a guard whose own listing command
#            could fail unnoticed, so the check it never ran read as a pass);
#   round 7: MUT-C5-CONSUMER-FAILS-OPEN (the producer's status checked and its
#            output never proved read, so a listing the loop failed to read was
#            indistinguishable from a clean one);
#   round 8: MUT-C1-QUALIFIER-CROSSES-A-PARAGRAPH (a fixed line window reached
#            past a blank line, so a qualifier excused a citation in a
#            neighbouring paragraph -- this file's own repair silenced C1);
#   round 9: MUT-C1-CRLF-DISSOLVES-A-PARAGRAPH (blankness was a field count, so
#            a document checked out with CRLF endings held no blank line at all,
#            round 8's clamp was inert, and the same qualifier excused the same
#            citation again -- one repair, silenced by a second route).
set -euo pipefail
export PATH="/usr/bin:/bin:$PATH"

script_dir="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
root="$(cd "$script_dir/../.." && pwd)"
cd "$root"

# failed is a COUNT, not a flag: the FAIL line reports it, and C5's self-test
# below reads that number to assert which checks failed without counting the
# child's output lines -- see the fixture's own comment for why that matters.
failed=0
error() { echo "$*" >&2; failed=$(( failed + 1 )); }

# block <file> <key>: the lines nested under a two-space-indented YAML key --
# an `on:` event such as `pull_request_target`, or a job such as `lint`. The
# block ends at the next key at that indentation or at the next top-level key.
# Keys may carry hyphens (`merge-gate`), or the lint block would run on into
# the next job and a gate invoked from the wrong job would count as invoked.
block() {
  awk -v key="  $2:" '
    $0 == key { inblock = 1; next }
    inblock && /^  [A-Za-z0-9_-]+:/ { inblock = 0 }
    inblock && /^[A-Za-z]/ { inblock = 0 }
    inblock { print }
  ' "$1"
}

# events <file>: the event keys under `on:`, one per line, in file order.
events() {
  awk '
    /^on:/ { inon = 1; next }
    inon && /^[A-Za-z]/ { inon = 0 }
    inon && match($0, /^  [A-Za-z_]+:/) { print substr($0, 3, RLENGTH - 3) }
  ' "$1"
}

# branches_line <file> <event>: the branch filter under one event, with the
# surrounding whitespace stripped. Every line under the event that starts with
# `branches:` is printed, so two filters -- or none -- fail the exact comparison.
branches_line() {
  block "$1" "$2" | grep -E '^\s*branches:' | sed -E 's/^\s+//; s/\s+$//' || true
}
# types_line <file> <event>: the activity-type filter under one event, same terms as above.
types_line() {
  block "$1" "$2" | grep -E '^\s*types:' | sed -E 's/^\s+//; s/\s+$//' || true
}

# --- C1. the documents exist; every path they name resolves, per occurrence --
# MUT-CONTRIBUTING-DELETED: a document this gate reads is required, not
# optional -- a missing one is a failure, never a vacuous pass.
# MUT-ROOT-PATH-MISSPELLED: bare document names must exist at the root, not only
# directory-prefixed paths. MUT-FORWARD-PATH-REUSED-AS-CURRENT: a qualified
# forward reference used to mark the PATH, so a second, unqualified occurrence of
# the same missing path passed as a current pointer. Each occurrence is judged
# on its own window now. A qualifier may say the path is coming, or that it
# deliberately does not exist ("there is **no** rust-toolchain.toml").
# MUT-C1-QUALIFIER-CROSSES-A-PARAGRAPH: the window was three lines before to
# four after AND NOTHING ELSE, so it reached across a blank line into the
# neighbouring prose and a qualifier there excused a citation it was never
# written about. Measured on 38283eae: the trap paragraph this pull request added
# to CLAUDE.md ends its first sentence in the words "must not exist", four lines
# below the src/export.rs citation and separated from it by a blank line; with
# that citation changed to a path that does not exist, the base gate exited 1
# naming it and this head exited 0 printing PASS. A
# qualifier BELONGS TO THE PARAGRAPH IT IS WRITTEN IN, so the window is clamped
# to the citation's own paragraph -- blank line to blank line -- and can only
# ever SHRINK, never reach further than the ±3/+4 it already had. What is still
# syntactic: a qualifier excuses every missing citation in its OWN paragraph,
# because nothing here reads which path a phrase refers to.
marker='arrives with|arrive with|not yet|until that merges|until it merges|lands with|forward reference|\*\*no |there is \*\*?no|does not exist|must not exist'

# excused <doc> <line_no>: is the occurrence on that line qualified? This is the
# whole of C1's qualification decision, in one place, so the regression test at
# the foot asserts what C1 asks and not a restatement of it.
excused() {
  local doc="$1" line_no="$2" from to para_from para_to
  from=$(( line_no > 3 ? line_no - 3 : 1 ))
  to=$(( line_no + 4 ))
  # The paragraph the occurrence sits in: the line after the nearest blank line
  # above it, to the line before the nearest blank line below it. A document
  # with no blank line above or below is one paragraph.
  #
  # BLANK IS /^[[:space:]]*$/, IN BOTH PREDICATES, AND NOT `!NF`.
  # MUT-C1-CRLF-DISSOLVES-A-PARAGRAPH: `!NF` asks awk how many FIELDS a line
  # holds, and awk's default separator is blanks -- space and tab. A carriage
  # return is neither, so on a document checked out with CRLF endings every
  # line holds a field, NO line is blank, both predicates run off the ends of
  # the document, and round 8's clamp below is inert: para_from is 1, para_to
  # is the last line, and the +-3/+4 window reaches across a blank line into a
  # neighbouring paragraph exactly as it did before -- PR276-R4-002, reachable
  # by a second route. Measured on 8f0f203a, CLAUDE.md's src/export.rs citation
  # changed to a path that does not exist: LF exited 1 naming it, the same
  # document in CRLF exited 0 printing PASS.
  #
  # BOTH predicates carry it, not the one a report happens to hit: they are the
  # two ends of the same paragraph, and a fix to either alone still lets the
  # other end run to the edge of the document.
  #
  # `[[:space:]]` includes the carriage return, which is why the convention
  # stops deciding where paragraphs end. It is a SUPERSET of `!NF` and not a
  # different rule: measured over every whitespace class, no line `!NF` called
  # blank is a field here (empty, spaces, tabs, and mixtures of them all still
  # blank), and the only lines whose classification moves are ones a reader
  # already sees as empty -- a lone carriage return, whitespace around one, a
  # form feed, a vertical tab. Text is untouched, `  x` with a trailing
  # carriage return included.
  para_from=$(awk -v n="$line_no" 'NR < n && /^[[:space:]]*$/ { last = NR } END { print last + 1 }' "$doc")
  para_to=$(awk -v n="$line_no" 'NR > n && /^[[:space:]]*$/ { print NR - 1; found = 1; exit } END { if (!found) print NR }' "$doc")
  if (( from < para_from )); then from=$para_from; fi
  if (( to > para_to )); then to=$para_to; fi
  sed -n "${from},${to}p" "$doc" | grep -qiE "$marker"
}

for doc in CLAUDE.md AGENTS.md CONTRIBUTING.md; do
  [[ -f "$doc" ]] || { error "$doc is missing: this gate requires it"; continue; }
  rooted=$(grep -oE '`(src|infra|\.github|\.config|scripts|standards|design|effects|acceptance|decisions|proposals|reviews|findings|examples|fixtures|docs)/[A-Za-z0-9_./-]*`' "$doc" | tr -d '`' || true)
  bare=$(grep -oE '`[A-Za-z0-9][A-Za-z0-9_.-]*\.(md|toml|lock)`' "$doc" | tr -d '`' || true)
  while IFS= read -r path; do
    [[ -z "$path" ]] && continue
    [[ -e "$path" ]] && continue
    while IFS= read -r line_no; do
      [[ -z "$line_no" ]] && continue
      excused "$doc" "$line_no" \
        || error "$doc:$line_no names \`$path\`, which does not exist at this head; this occurrence is neither marked as a forward reference nor stated as deliberately absent within its own paragraph"
    done < <(grep -nF -- "\`$path\`" "$doc" | cut -d: -f1)
  done < <(printf '%s\n%s\n' "$rooted" "$bare" | grep -v '^$' | sort -u)
done

# A claim that another document is stale must not outlive the fix. This is the
# sentence PR #20's review caught by hand: CLAUDE.md asserted CONTRIBUTING.md
# omitted --all-features while the same commit added it. The pattern is the
# claim; a differently worded claim is outside C1.
if [[ -f CLAUDE.md && -f CONTRIBUTING.md ]] \
   && grep -Fq -- '--all-features' CONTRIBUTING.md \
   && grep -qiE 'CONTRIBUTING\.md.{0,40}(omits|is stale|does not (carry|include))' CLAUDE.md; then
  error "CLAUDE.md claims CONTRIBUTING.md omits --all-features, but CONTRIBUTING.md carries it at this head"
fi

# --- C2. MSRV: ci.yml's msrv job agrees with Cargo.toml ----------------------
# MUT-CI-MSRV-TOOLCHAIN-DRIFT: the msrv job could move to 1.86.0 while
# Cargo.toml still promised 1.85. The job's toolchain is compared with
# rust-version directly; no document is consulted.
rust_version=$(sed -nE 's/^rust-version\s*=\s*"([0-9]+\.[0-9]+(\.[0-9]+)?)"\s*$/\1/p' Cargo.toml | head -1)
[[ -n "$rust_version" ]] || error "Cargo.toml carries no rust-version to pin the msrv job against"
msrv_toolchains=$(block .github/workflows/ci.yml msrv | grep -E '^\s*toolchain:' | sed -E 's/^\s*toolchain:\s*//; s/\s+$//' || true)
if [[ -z "$msrv_toolchains" ]]; then
  error "ci.yml has no msrv job selecting a toolchain"
elif [[ "$(wc -l <<< "$msrv_toolchains")" -ne 1 ]]; then
  error "ci.yml msrv job must select exactly one toolchain, got: $(tr '\n' ' ' <<< "$msrv_toolchains")"
elif [[ -n "$rust_version" && "$msrv_toolchains" != "$rust_version" && "$msrv_toolchains" != "$rust_version".* ]]; then
  error "ci.yml msrv job runs toolchain $msrv_toolchains but Cargo.toml rust-version is $rust_version"
fi

# --- C3. the gate inventory: tree == lint-job invocations; CLAUDE.md's count --
# MUT-GATE-COUNT-STALE: a count is a fact about the tree; check it.
# MUT-CI-BASH-GATE-OMITTED: files in the tree prove nothing about CI running
# them; every test-*.sh must be invoked by a `- run: bash .github/scripts/<name>`
# line inside the lint job's own block, and the lint job must invoke nothing the
# tree does not carry. An invocation from another job does not count: block()
# ends at the next job.
tree_gates=$(ls .github/scripts/test-*.sh 2>/dev/null | sed 's|^\.github/scripts/||' | sort -u)
lint_gates=$(block .github/workflows/ci.yml lint \
  | grep -oE '^\s*- run: bash \.github/scripts/test-[A-Za-z0-9_.-]+\.sh\s*$' \
  | sed -E 's|^\s*- run: bash \.github/scripts/||; s|\s*$||' | sort -u || true)
findings_gates=$(block .github/workflows/ci.yml findings-gates \
  | grep -oE '^\s*- run: bash \.github/scripts/test-[A-Za-z0-9_.-]+\.sh\s*$' \
  | sed -E 's|^\s*- run: bash \.github/scripts/||; s|\s*$||' | sort -u || true)
[[ -n "$lint_gates" ]] || error "ci.yml's lint job invokes no .github/scripts/test-*.sh gate"
[[ -n "$findings_gates" ]] || error "ci.yml's findings-gates job invokes no .github/scripts/test-*.sh gate"
while IFS= read -r gate; do
  [[ -z "$gate" ]] && continue
  grep -qxF "$gate" <<< "$lint_gates" \
    || error ".github/scripts/$gate exists but ci.yml's lint job never runs it"
  grep -qxF "$gate" <<< "$findings_gates" \
    || error ".github/scripts/$gate exists but ci.yml's findings-gates job never runs it"
done <<< "$tree_gates"
while IFS= read -r gate; do
  [[ -z "$gate" ]] && continue
  grep -qxF "$gate" <<< "$tree_gates" \
    || error "ci.yml's lint job runs .github/scripts/$gate, which is not in the tree"
done <<< "$lint_gates"
while IFS= read -r gate; do
  [[ -z "$gate" ]] && continue
  grep -qxF "$gate" <<< "$tree_gates" \
    || error "ci.yml's findings-gates job runs .github/scripts/$gate, which is not in the tree"
done <<< "$findings_gates"
actual_gates=$(printf '%s\n' "$tree_gates" | grep -c . || true)
if [[ -f CLAUDE.md ]]; then
  while IFS= read -r claimed; do
    [[ -z "$claimed" ]] && continue
    [[ "$claimed" == "$actual_gates" ]] \
      || error "CLAUDE.md claims $claimed \`test-*.sh\` gates; the tree has $actual_gates"
  done < <(grep -oE '[0-9]+ `test-\*\.sh` gates' CLAUDE.md | grep -oE '^[0-9]+')
  grep -qE '[0-9]+ `test-\*\.sh` gates' CLAUDE.md \
    || error "CLAUDE.md must state the gate count as 'N \`test-*.sh\` gates' so it can be checked"
fi

# --- C4. the trigger contract, pinned exactly --------------------------------
# MUT-CI-PR-BRANCH-MASKED: each event's own block, never the whole file.
# MUT-MASTER-TRIGGERS-REMOVED: requiring the integration branch to be present
# let master be removed; the branch list is compared for exact equality, which
# is what keeps a second base from being added unnoticed now that the list is
# master alone. MUT-INVALIDATOR-MASTER-REMOVED: forbidding the
# integration-branch name is not pinning master; the invalidator's filter is
# compared for exact equality too. The event set of every workflow is pinned as
# well, so a trigger cannot be added or removed unnoticed.
# MAINTAINING.md, Repository rules
branch_list='branches: [master]'
pin_events() {  # pin_events <file> <expected events, sorted, space separated>
  local f="$1" want="$2" got
  got="$(events "$f" | sort | tr '\n' ' ' | sed -E 's/ +$//')"
  [[ "$got" == "$want" ]] \
    || error "$f must trigger on exactly [$want], got [${got:-<none>}]"
}
pin_branches() {  # pin_branches <file> <event> <expected branches line>
  local f="$1" event="$2" want="$3" got
  got="$(branches_line "$f" "$event")"
  [[ "$got" == "$want" ]] \
    || error "$f: $event must carry exactly '$want', got: ${got:-<none>}"
}
pin_types() {  # pin_types <file> <event> <expected types line>
  local f="$1" event="$2" want="$3" got
  got="$(types_line "$f" "$event")"
  [[ "$got" == "$want" ]] \
    || error "$f: $event must carry exactly '$want', got: ${got:-<none>}"
}
for f in .github/workflows/ci.yml .github/workflows/pr-policy.yml; do
  [[ -f "$f" ]] || error "$f is missing"
done
# merge_group is pinned on both workflows and on the same branch list: an entry
# the queue builds for a listed base must receive both required contexts, or it
# sits in the queue until it times out (MAINTAINING.md, Repository rules). Its
# activity type is pinned to checks_requested: an unpinned merge_group
# subscribes to every activity type GitHub adds later, and both contexts would
# start running on them.
merge_group_types='types: [checks_requested]'
ci_pr_types='types: [opened, synchronize, reopened]'
if [[ -f .github/workflows/ci.yml ]]; then
  pin_events .github/workflows/ci.yml "merge_group pull_request push"
  pin_branches .github/workflows/ci.yml push "$branch_list"
  pin_branches .github/workflows/ci.yml pull_request "$branch_list"
  pin_types .github/workflows/ci.yml pull_request "$ci_pr_types"
  pin_branches .github/workflows/ci.yml merge_group "$branch_list"
  pin_types .github/workflows/ci.yml merge_group "$merge_group_types"
fi
if [[ -f .github/workflows/pr-policy.yml ]]; then
  pin_events .github/workflows/pr-policy.yml "merge_group pull_request"
  pin_branches .github/workflows/pr-policy.yml pull_request "$branch_list"
  pin_branches .github/workflows/pr-policy.yml merge_group "$branch_list"
  pin_types .github/workflows/pr-policy.yml merge_group "$merge_group_types"
  pr_policy_cancel="$(awk '
    /^concurrency:/ { in_c=1; next }
    in_c && /^[^[:space:]#]/ { exit }
    in_c && /^[[:space:]]+cancel-in-progress:/ { sub(/^[[:space:]]+/, ""); print }
  ' .github/workflows/pr-policy.yml)"
  [[ "$pr_policy_cancel" == "cancel-in-progress: false" ]] \
    || error ".github/workflows/pr-policy.yml concurrency must set 'cancel-in-progress: false' so edited + ready_for_review events queue instead of cancelling, got: ${pr_policy_cancel:-<none>}"
fi
# --- C7. fast-path mirrors of Rust doc checks -------------------------------
# Mirror src/export.rs's full canonical category-token check on MAINTAINING.md
# (both required backticked hyphen tokens AND forbidden stale underscore
# spellings) and src/effects/tests.rs's existence check on
# standards/02_standards_automated_baseline.md so fast-path pull requests catch
# regressions immediately instead of failing later in merge_group.
if [[ -f MAINTAINING.md ]]; then
  for cat_token in crash-consistency security-trust docs-contract; do
    grep -Fq "\`${cat_token}\`" MAINTAINING.md \
      || error "MAINTAINING.md must retain canonical category token \`${cat_token}\` (pinned by src/export.rs)"
  done
  for stale_token in crash_consistency security_trust docs_contract; do
    ! grep -Fq "$stale_token" MAINTAINING.md \
      || error "MAINTAINING.md must not carry stale underscore category token '${stale_token}' (refused by src/export.rs)"
  done
else
  error "MAINTAINING.md is missing"
fi
[[ -f standards/02_standards_automated_baseline.md ]] \
  || error "standards/02_standards_automated_baseline.md is missing (pinned by src/effects/tests.rs)"

# --- C5. the finding ledger lives at findings/ and nowhere else -------------
# Git tracks files, not directories. reviews/findings/ was moved to findings/
# on 2026-09-12 (pull request #276). A branch cut before the move that ADDS a
# file under the old prefix merges with no conflict -- the move deleted the old
# paths and the branch adds new ones -- and master ends up with both
# directories, the old one holding findings that no gate, lane rule or ledger
# reads any more. A branch that MODIFIES an old path raises a modify/rename
# conflict and needs no help from here. `git ls-files` answers from the index,
# which on a clean checkout is the commit under test; the prefix test is bash's
# own, case-sensitive whatever core.ignorecase says, so reviews/FINDINGS.md --
# the closed ledger, which differs from the moved directory only in case -- is
# never matched. The message says what to do, because whoever reads it is in
# the middle of a rebase.
#
# THE LISTING'S STATUS IS CHECKED BEFORE ITS OUTPUT IS BELIEVED, AND THE
# LISTING IS THEN PROVED TO HAVE BEEN READ TO ITS END.
#
# MUT-C5-PRODUCER-FAILS-OPEN: this loop read `done < <(git ls-files -z)`, and
# BASH DISCARDS A PROCESS SUBSTITUTION'S EXIT STATUS -- what the loop reports is
# the loop's own status and the producer's belongs to nobody. `git ls-files -z`
# exits 128 on an index it cannot read and on no repository at all; either way
# the loop body then ran ZERO times, old_ledger_paths stayed empty, the `if`
# below was skipped, and this gate printed `documentation consistency fixtures:
# PASS` and exited 0. Two review lenses reproduced that independently on one
# head, one with `chmod 000` on the index and one with a corrupt GIT_INDEX_FILE.
# A guard that passes when its own producer fails is worse than no guard,
# because it reports a protection that was never applied. So the listing is
# written to a FILE, where the status belongs to the command that wrote it, and
# a producer failure is an `error` and not a pass -- the rule
# .github/scripts/changed-in-range.sh states at its own added-findings loop for
# the same reason.
#
# MUT-C5-CONSUMER-FAILS-OPEN: and that status check is only HALF THE PIPE.
# CHECKING A PRODUCER'S STATUS DOES NOT ESTABLISH THAT ITS OUTPUT WAS CONSUMED:
# it answers "did the command succeed", and says nothing about whether what it
# wrote was read. `while ... done < "$tracked_paths"` TREATS A FAILED READ AS
# END OF FILE -- bash's read builtin reports EIO exactly as it reports EOF -- so
# the loop stopped, old_ledger_paths stayed empty, the `if` below was skipped
# again, and an UNREAD listing was indistinguishable from a clean one. A review
# lens injected read(2) EIO for this file alone (an LD_PRELOAD shim keyed on the
# temporary directory, the reviewed tree never edited): the gate printed
# `read error: Input/output error`, then `documentation consistency fixtures:
# PASS`, and exited 0. The FILE the producer fix introduced is what made that
# injection possible -- the process substitution it replaced had no intermediate
# file to fault -- so this hole arrived with that fix and not before it.
#
# THE REPAIR IS A COMPLETENESS CHECK AND NOT A THIRD STATUS CHECK. `-z`
# terminates every record with a NUL, so the number of records the producer
# wrote is a fact about the file: it is counted from the file BEFORE the loop
# runs, in its own status-checked command, and the loop must reach it. A SHORT
# READ IS AN `error` HERE AND NEVER AN EMPTY RESULT. Both regression tests are
# at the foot of this file.
# Scan a list of files for retired `//! Extended notes:` pointers. Fails closed
# if grep exits > 1 (read error, missing file, tool error) or if any match is
# found. Returns 0 when clean, 1 on match or scan failure (having called error).
c5_scan_retired_markers() {
  local marker_status=0 retired_markers=''
  retired_markers="$(grep -nH -E '^//![[:space:]]*Extended notes:' -- "$@")" \
    || marker_status=$?
  if (( marker_status > 1 )); then
    error "C5 could not scan tracked src/*.rs files for retired \`//! Extended notes:\` pointers: grep exited $marker_status"
    return 1
  elif (( marker_status == 0 )) || [[ -n "$retired_markers" ]]; then
    error "C5: retired \`//! Extended notes:\` pointer(s) found under src/ (docs/internals/ is retired):"
    error "$retired_markers"
    return 1
  fi
  return 0
}

c5_check_repo() {  # c5_check_repo <repo-dir> [selftest-arg1] [selftest-arg2]
  local repo="$1" arg1="${2:-}" arg2="${3:-}"
  local old_ledger_paths='' retired_internals_paths=''
  local -a src_rs_paths=()
  local tracked_paths ls_files_status=0 count_status=0 records_written=0 records_parsed=0 path=''
  tracked_paths="$(mktemp)"
  git -C "$repo" ls-files -z > "$tracked_paths" || ls_files_status=$?
  if (( ls_files_status != 0 )); then
    error "C5 could not read this head's tracked paths: git ls-files -z exited $ls_files_status, so the retired prefixes are UNCHECKED; that is a failure and not a pass"
  else
    # One NUL per record is what the producer wrote, so this is the count the loop
    # below has to reach. It is taken from the file BEFORE the loop reads it, and
    # in its own right: `tr | wc` reads the whole file under `pipefail`, so a read
    # that fails here is a failed MEASUREMENT and not a count of zero. A failed
    # measurement is pinned to -1, a count no loop can reach, so the comparison
    # below REFUSES on its own even if the status check that names the failure is
    # ever dropped: the verdict fails closed structurally and the status check is
    # there to say why.
    records_written="$(tr -dc '\000' < "$tracked_paths" | wc -c)" || { count_status=$?; records_written=-1; }
    # The consumer fixture's fault, injected BY ARGUMENT AND NEVER BY ENVIRONMENT
    # and only between the count and the loop: an emptied listing is what a read
    # that fails at its first byte looks like from where the loop stands.
    if [[ "$arg1" == --child-of-c5-selftest && "$arg2" == --lose-the-listing-after-counting-it ]]; then
      : > "$tracked_paths"
    fi
    while IFS= read -r -d '' path; do
      records_parsed=$(( records_parsed + 1 ))
      if [[ "$path" == reviews/findings/* ]]; then
        old_ledger_paths+="  $path"$'\n'
      elif [[ "$path" == docs/internals/* ]]; then
        retired_internals_paths+="  $path"$'\n'
      elif [[ "$path" == src/*.rs ]]; then
        src_rs_paths+=("$repo/$path")
      fi
    done < "$tracked_paths"
    if (( count_status != 0 )); then
      error "C5 could not measure this head's tracked-path listing: counting its NUL-terminated records exited $count_status, so the retired prefixes are UNCHECKED; that is a failure and not a pass"
    elif (( records_parsed != records_written )); then
      error "C5 read $records_parsed of the $records_written records git ls-files -z wrote: the listing was not consumed to its end, so the retired prefixes are UNCHECKED. A short read is an error here and never an empty result"
    elif (( ${#src_rs_paths[@]} == 0 )); then
      error "C5 found no tracked src/*.rs files in git ls-files -z, so retired \`//! Extended notes:\` pointers are UNCHECKED"
    else
      c5_scan_retired_markers "${src_rs_paths[@]}" || true
    fi
  fi
  rm -f -- "$tracked_paths"
  if [[ -n "$old_ledger_paths" ]]; then
    error "reviews/findings/ was moved to findings/ in pull request #276 (2026-09-12) and must not come back. This head tracks these paths under the old prefix:"
    error "${old_ledger_paths%$'\n'}"
    error "Rebase onto master and move them under findings/ with git mv: nothing reads reviews/findings/ any more, so a finding left there is filed nowhere."
  fi
  if [[ -n "$retired_internals_paths" ]]; then
    error "docs/internals/ was retired on 2026-12-15 and must not come back. This head tracks these paths under the retired prefix:"
    error "${retired_internals_paths%$'\n'}"
    error "Remove docs/internals/ files and keep concise Rustdoc inline in src/ (CODING_STANDARDS.md §13)."
  fi
}

c5_check_repo "$root" "${1:-}" "${2:-}"

# --- C1's regression test: a qualifier belongs to its own paragraph, and the
# --- line-ending convention does not move the paragraph ----------------------
# MUT-C1-QUALIFIER-CROSSES-A-PARAGRAPH and MUT-C1-CRLF-DISSOLVES-A-PARAGRAPH are
# killed here rather than by hand. Both were invisible to every fixture this
# repository had, because the only documents C1 reads are CLAUDE.md and
# CONTRIBUTING.md and both must keep passing: the weakening shows only when a
# citation in one of them is made to dangle, which a gate cannot do to its own
# repository. `excused` is the whole of the decision, so a fixture document pins
# it.
#
# EVERY ROW RUNS TWICE, ON THE SAME DOCUMENT IN BOTH CONVENTIONS, AND EXPECTS
# THE SAME ANSWER EITHER WAY. Round 8's fixture was LF-only, which is how a
# CRLF document walked past this file's own regression test without failing it.
# What is asserted is therefore the property -- the convention a document is
# written in does not change which lines count as blank -- as an equality across
# the two columns, and not one more case bolted beside the last one.
#
# WHAT WOULD STILL PASS IF THE CLAMP WERE GONE: rows 1 and 2 in the LF column,
# and only those -- they are the rows that need a blank line to be honoured.
# Rows 3 and 4 hold either way and are here so the clamp cannot be "fixed" by
# narrowing the window to the citation's own line, which would refuse a
# qualification that merely wrapped. Row 5 is the other bound: inside one
# paragraph the +-3/+4 window still applies, so clamping widened nothing.
# WHAT WOULD STILL PASS IF THE BLANKNESS PREDICATES WERE A FIELD COUNT AGAIN:
# nothing in the CRLF column, and row 6 in neither column. Row 6 is the blank
# line that is not empty -- a separator holding whitespace AROUND a stray
# carriage return, which `!NF` saw as a field and which a trailing-only strip
# (`sed 's/\r$//'`) would still see as one. It is appended with printf because
# the here-document above is quoted, and the carriage return has to be a byte.
if [[ "${1:-}" != --child-of-c5-selftest ]]; then
  c1_doc="$(mktemp)"
  c1_doc_crlf="$(mktemp)"
  cat > "$c1_doc" <<'C1FIXTURE'
**`src/a-no-qualifier.rs` is cited here.** Nothing in this paragraph
qualifies it.

**`other/thing.md` must not exist.** A separate paragraph, whose qualifier
belongs to the citation on this line and to no other.

**`src/b-below-a-qualifier.rs` is cited here.** The marker three lines above
belongs to the paragraph above and not to this one.

**`src/c-wrapped.rs` is cited here.** The qualifier for it
does not exist yet, and it is written on the next line of the same paragraph.

**`src/d-same-line.rs` does not exist.** One line, one paragraph.

A paragraph that does not exist as a qualifier for the citation below it.
Line two.
Line three.
Line four.
Line five cites `src/e-too-far.rs`.
C1FIXTURE
  printf '%s\n' '' \
    '**`src/f-stray-cr.rs` is cited here.** The separator below holds' \
    'whitespace around a carriage return, and it still ends this paragraph.' \
    >> "$c1_doc"
  printf ' \r \n' >> "$c1_doc"
  printf '%s\n' 'A neighbouring paragraph, in which the file does not exist.' >> "$c1_doc"
  # The same document, every line ending CRLF. Stripping first keeps row 6's
  # interior carriage return the only one that is not a line ending.
  sed -e 's/\r$//' -e 's/$/\r/' "$c1_doc" > "$c1_doc_crlf"
  c1_case() {  # c1_case <line> <yes|no> <what>
    local line_no="$1" want="$2" what="$3" convention doc got
    for convention in LF CRLF; do
      case "$convention" in
        LF) doc="$c1_doc" ;;
        *)  doc="$c1_doc_crlf" ;;
      esac
      got=no
      excused "$doc" "$line_no" && got=yes
      [[ "$got" == "$want" ]] \
        || error "C1 qualification, $convention, line $line_no ($what): excused=$got, and excused=$want was expected"
    done
  }
  c1_case 1  no  'a marker in the paragraph BELOW must not excuse it'
  c1_case 7  no  'a marker in the paragraph ABOVE must not excuse it'
  c1_case 10 yes 'a marker on the next line of the same paragraph excuses it'
  c1_case 13 yes 'a marker on the occurrence own line excuses it'
  c1_case 19 no  'a marker four lines above, inside one paragraph, is still out of the window'
  c1_case 21 no  'whitespace around a carriage return is a blank line, so the marker below it is in the next paragraph'
  rm -f "$c1_doc" "$c1_doc_crlf"
fi

# --- C5's regression tests: a listing that fails must go RED, never green ----
# MUT-C5-PRODUCER-FAILS-OPEN and MUT-C5-CONSUMER-FAILS-OPEN are killed here
# rather than by hand, because both mutations were invisible to every fixture
# this repository had: the gate passed.
#
# THE PRODUCER CHILD re-runs the whole gate with GIT_DIR pointing at a path that
# cannot be a directory, so `git ls-files` exits 128 without anything touching
# the index this run is reading.
#
# THE CONSUMER CHILD re-runs the whole gate against THIS repository, where git
# works and C5 would otherwise pass, and empties the listing between the count
# and the loop -- what a read failing at its first byte looks like from the
# loop. With the record comparison deleted that child prints `documentation
# consistency fixtures: PASS` and exits 0; with it, it exits 1 naming the short
# read. A truncated file is a stand-in for the observable effect of a failed
# read(2), not for the syscall: the syscall itself was reproduced by a review
# lens with an LD_PRELOAD shim, which is not something a gate can carry.
#
# WHAT IS ASSERTED IS OUTCOMES, NOT A COUNT OF THE CHILD'S OUTPUT LINES. The
# first version of this fixture required the producer child to say exactly three
# things. That pinned a property worth keeping -- C5 is the only check here that
# speaks to git, so nothing else can fail when git does -- but it pinned it
# through git's diagnostics as well as this gate's, and git has more to say when
# it is asked to: under GIT_TRACE2=1 the child said NINE things rather than
# three (measured on this box, git 2.43.0), so anyone who set that variable to
# investigate a gate got a failure caused by their own tracing -- the gate
# exited 1 under GIT_TRACE2=1 and 0 without it, on a tree where nothing else
# had changed. The property now rides on the error count the FAIL line reports
# instead -- exactly one error is C5 refusing and no other check failing --
# which no amount of tracing, and no wording of git's own messages, can move.
#
# git's diagnostic is still required and still deliberately not silenced: C5's
# message carries the status and git's carries the reason, and the reader of a
# red gate wants both. What is matched is the GIT_DIR value inside git's
# message, which no check here prints; the literal `fatal:` is NOT matched,
# because git translates that prefix where message catalogues are installed and
# the fixture would then fail on the reader's locale -- the same class of
# defect as the line count.
#
# THE CHILDREN ARE TOLD WHAT TO DO BY ARGUMENT AND NOT BY ENVIRONMENT: a
# variable that suppresses a test, or injects a fault, is a variable a stale
# export suppresses or injects with, and nothing invokes this gate with
# arguments.
if [[ "${1:-}" != --child-of-c5-selftest ]]; then
  self="$script_dir/${BASH_SOURCE[0]##*/}"
  only_c5_failed='documentation consistency fixtures: FAIL (errors: 1)'

  producer_status=0
  producer_out="$(GIT_DIR=/dev/null/not-a-git-repository \
    "$BASH" "$self" --child-of-c5-selftest 2>&1)" \
    || producer_status=$?
  producer_said="${producer_out//$'\n'/ | }"
  (( producer_status != 0 )) \
    || error "C5 passed with a failing git ls-files: the producer child exited 0 and said: $producer_said"
  [[ "$producer_out" == *'git ls-files -z exited 128'* ]] \
    || error "C5 must name the producer that failed; the producer child said: $producer_said"
  [[ "$producer_out" == *'/dev/null/not-a-git-repository'* ]] \
    || error "git's own diagnostic must reach the reader of a red gate, naming the repository it could not open; the producer child said: $producer_said"
  [[ "$producer_out" == *"$only_c5_failed"* ]] \
    || error "a child run with no repository must fail C5 and no other check, because C5 is the only check here that speaks to git; the producer child said: $producer_said"

  consumer_status=0
  consumer_out="$("$BASH" "$self" --child-of-c5-selftest --lose-the-listing-after-counting-it 2>&1)" \
    || consumer_status=$?
  consumer_said="${consumer_out//$'\n'/ | }"
  (( consumer_status != 0 )) \
    || error "C5 passed with a listing it never read: the consumer child exited 0 and said: $consumer_said"
  [[ "$consumer_out" == *'was not consumed to its end'* ]] \
    || error "C5 must name the short read; the consumer child said: $consumer_said"
  [[ "$consumer_out" == *"$only_c5_failed"* ]] \
    || error "a child run whose listing went unread must fail C5 and no other check; the consumer child said: $consumer_said"

  # --- C6: classify-ci-paths.sh fixtures -------------------------------------
  # Guarded outside `--child-of-c5-selftest` so the C5 producer child (run with
  # GIT_DIR=/dev/null/not-a-git-repository) still fails C5 alone.
  classifier="$script_dir/classify-ci-paths.sh"
  if [[ ! -x "$classifier" ]]; then
    error "missing executable classifier script: $classifier"
  else
    cls_tmp="$(mktemp -d)"
    cls_repo="$cls_tmp/repo"
    cls_git() {
      env -u GIT_DIR -u GIT_WORK_TREE -u GIT_INDEX_FILE \
        GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_SYSTEM=/dev/null \
        git -C "$cls_repo" "$@"
    }
    env -u GIT_DIR -u GIT_WORK_TREE -u GIT_INDEX_FILE \
      GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_SYSTEM=/dev/null \
      git init -q -b master "$cls_repo"
    cls_git config user.email ci@upstroke.local
    cls_git config user.name "upstroke CI"
    cls_git config commit.gpgsign false
    cls_git config gc.auto 0
    cls_git config core.hooksPath /dev/null
    mkdir -p "$cls_repo/findings" "$cls_repo/src" "$cls_repo/standards" \
      "$cls_repo/design" "$cls_repo/scripts" "$cls_repo/.github/scripts" \
      "$cls_repo/.github/workflows" "$cls_repo/fixtures"
    printf 'fn main() {}\n' > "$cls_repo/src/main.rs"
    printf 'seed\n' > "$cls_repo/findings/P3_correctness_202612140000_seed-finding.md"
    printf 'readme\n' > "$cls_repo/findings/README.md"
    printf 'process\n' > "$cls_repo/findings/PROCESS.md"
    printf 'maintaining\n' > "$cls_repo/MAINTAINING.md"
    printf 'claude\n' > "$cls_repo/CLAUDE.md"
    printf 'root-readme\n' > "$cls_repo/README.md"
    printf 'std02\n' > "$cls_repo/standards/02_standards_automated_baseline.md"
    printf 'std16\n' > "$cls_repo/standards/16_standards_review_checklist.md"
    printf 'des01\n' > "$cls_repo/design/01_design_summary.md"
    printf 'des15\n' > "$cls_repo/design/15_design_event_log_resume_run_layout.md"
    printf 'des25\n' > "$cls_repo/design/25_design_export_decisions_schema.md"
    printf 'des27\n' > "$cls_repo/design/27_design_capacity_protocol.md"
    printf 'pr-tpl\n' > "$cls_repo/.github/pull_request_template.md"
    printf '#!/usr/bin/env bash\n' > "$cls_repo/scripts/lane.sh"
    printf '#!/usr/bin/env bash\n' > "$cls_repo/scripts/pr-ready-audit.sh"
    chmod +x "$cls_repo/scripts/pr-ready-audit.sh"
    printf '#!/usr/bin/env python3\n' > "$cls_repo/scripts/pr-review-parse.py"
    printf '#!/usr/bin/env bash\n' > "$cls_repo/.github/scripts/test-pr-ready-audit.sh"
    chmod +x "$cls_repo/.github/scripts/test-pr-ready-audit.sh"
    printf '#!/usr/bin/env bash\n' > "$cls_repo/.github/scripts/classify-ci-paths.sh"
    chmod +x "$cls_repo/.github/scripts/classify-ci-paths.sh"
    printf 'name: CI\n' > "$cls_repo/.github/workflows/ci.yml"
    printf 'plan\n' > "$cls_repo/fixtures/sample-plan.md"
    cls_git add .
    cls_git commit -q -m "seed"
    cls_base="$(cls_git rev-parse HEAD)"

    cls_check() {
      local label="$1" ev="$2" bsha="$3" hsha="$4" want_rc="$5" want_mode="$6"
      local got_out="" got_rc=0 out_file="$cls_tmp/gh-out"
      : > "$out_file"
      got_out="$(cd "$cls_repo" && env -u GIT_DIR -u GIT_WORK_TREE -u GIT_INDEX_FILE \
        GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_SYSTEM=/dev/null \
        EVENT_NAME="$ev" PR_BASE_SHA="$bsha" PR_HEAD_SHA="$hsha" \
        GITHUB_OUTPUT="$out_file" "$BASH" "$classifier" 2>&1)" || got_rc=$?
      if (( got_rc != want_rc )); then
        error "classify-ci-paths [$label]: exit $got_rc, want $want_rc (output: $got_out)"
        return
      fi
      if (( want_rc == 0 )); then
        local file_mode
        file_mode="$(tr -d '\r\n' < "$out_file")"
        if [[ "$file_mode" != "mode=$want_mode" ]]; then
          error "classify-ci-paths [$label]: GITHUB_OUTPUT='$file_mode', want 'mode=$want_mode'"
        fi
      fi
    }

    # 1. Pure finding add -> findings_only on pull_request, full on merge_group & push
    cls_git checkout -q -b b-add "$cls_base"
    printf 'new\n' > "$cls_repo/findings/P2_liveness_202612140001_new-finding.md"
    cls_git add findings/P2_liveness_202612140001_new-finding.md
    cls_git commit -q -m "add finding"
    h_add="$(cls_git rev-parse HEAD)"
    cls_check "add-finding pr" pull_request "$cls_base" "$h_add" 0 findings_only
    cls_check "add-finding merge_group" merge_group "$cls_base" "$h_add" 0 full
    cls_check "add-finding push" push "$cls_base" "$h_add" 0 full

    # 2. Pure finding modify -> findings_only
    cls_git checkout -q -b b-mod "$cls_base"
    printf 'updated\n' >> "$cls_repo/findings/P3_correctness_202612140000_seed-finding.md"
    cls_git add findings/P3_correctness_202612140000_seed-finding.md
    cls_git commit -q -m "mod finding"
    cls_check "mod-finding" pull_request "$cls_base" "$(cls_git rev-parse HEAD)" 0 findings_only

    # 3. Pure finding delete -> findings_only
    cls_git checkout -q -b b-del "$cls_base"
    cls_git rm -q findings/P3_correctness_202612140000_seed-finding.md
    cls_git commit -q -m "del finding"
    cls_check "del-finding" pull_request "$cls_base" "$(cls_git rev-parse HEAD)" 0 findings_only

    # 4. Empty diff -> full
    cls_check "empty-diff" pull_request "$cls_base" "$cls_base" 0 full

    # 5. Core docs & findings process docs: modify -> findings_only, delete -> full
    cls_git checkout -q -b b-readme "$cls_base"
    printf 'edit\n' >> "$cls_repo/findings/README.md"
    printf 'edit\n' >> "$cls_repo/findings/PROCESS.md"
    printf 'edit\n' >> "$cls_repo/MAINTAINING.md"
    printf 'edit\n' >> "$cls_repo/CLAUDE.md"
    printf 'edit\n' >> "$cls_repo/.github/pull_request_template.md"
    cls_git add findings/README.md findings/PROCESS.md MAINTAINING.md CLAUDE.md .github/pull_request_template.md
    cls_git commit -q -m "edit core docs"
    cls_check "core-docs-modify" pull_request "$cls_base" "$(cls_git rev-parse HEAD)" 0 findings_only

    cls_git checkout -q -b b-del-maint "$cls_base"
    cls_git rm -q MAINTAINING.md
    cls_git commit -q -m "delete maintaining"
    cls_check "maintaining-delete" pull_request "$cls_base" "$(cls_git rev-parse HEAD)" 0 full

    cls_git checkout -q -b b-del-proc "$cls_base"
    cls_git rm -q findings/PROCESS.md
    cls_git commit -q -m "delete process"
    cls_check "findings-process-delete" pull_request "$cls_base" "$(cls_git rev-parse HEAD)" 0 full

    # 5b. Rust-compiled markdown files (README.md, design/15, 25, 27 incl. case variant, fixtures/*) -> ALWAYS full
    for rust_md in README.md design/15_design_event_log_resume_run_layout.md \
                   design/25_design_export_decisions_schema.md \
                   design/27_design_capacity_protocol.md \
                   fixtures/sample-plan.md; do
      b_safe="${rust_md//\//_}"
      cls_git checkout -q -b "b-rmd-$b_safe" "$cls_base"
      printf 'edit\n' >> "$cls_repo/$rust_md"
      cls_git add "$rust_md"
      cls_git commit -q -m "edit $rust_md"
      cls_check "rust-md-$b_safe" pull_request "$cls_base" "$(cls_git rev-parse HEAD)" 0 full
    done

    cls_git checkout -q -b b-rmd-case "$cls_base"
    printf 'case-collision\n' > "$cls_repo/design/15_Design_Event_Log_Resume_Run_Layout.md"
    cls_git add design/15_Design_Event_Log_Resume_Run_Layout.md
    cls_git commit -q -m "case variant of Rust-compiled design doc"
    cls_check "rust-md-case-variant" pull_request "$cls_base" "$(cls_git rev-parse HEAD)" 0 full

    cls_git checkout -q -b b-win-res "$cls_base"
    printf 'reserved\n' > "$cls_repo/standards/aux.md"
    cls_git add standards/aux.md
    cls_git commit -q -m "windows reserved name"
    cls_check "win-reserved-name" pull_request "$cls_base" "$(cls_git rev-parse HEAD)" 0 full

    # 5c. Non-Rust-compiled standards/ & design/ docs -> findings_only (add/mod/del), EXCEPT deleting standards/02 -> full
    cls_git checkout -q -b b-std-des "$cls_base"
    printf 'edit\n' >> "$cls_repo/standards/02_standards_automated_baseline.md"
    printf 'edit\n' >> "$cls_repo/standards/16_standards_review_checklist.md"
    printf 'new-std\n' > "$cls_repo/standards/99_standards_extra.md"
    printf 'edit\n' >> "$cls_repo/design/01_design_summary.md"
    cls_git add standards/02_standards_automated_baseline.md standards/16_standards_review_checklist.md standards/99_standards_extra.md design/01_design_summary.md
    cls_git commit -q -m "edit std and design"
    cls_check "std-design-add-mod" pull_request "$cls_base" "$(cls_git rev-parse HEAD)" 0 findings_only

    cls_git checkout -q -b b-del-std16 "$cls_base"
    cls_git rm -q standards/16_standards_review_checklist.md
    cls_git commit -q -m "delete std16"
    cls_check "std16-delete" pull_request "$cls_base" "$(cls_git rev-parse HEAD)" 0 findings_only

    cls_git checkout -q -b b-del-std02 "$cls_base"
    cls_git rm -q standards/02_standards_automated_baseline.md
    cls_git commit -q -m "delete std02"
    cls_check "std02-delete" pull_request "$cls_base" "$(cls_git rev-parse HEAD)" 0 full

    # 5d. Policy & shell-gate scripts -> findings_only (100644 and 100755, A/M/D), EXCEPT classify-ci-paths.sh & workflows -> full
    cls_git checkout -q -b b-scripts "$cls_base"
    printf '# edit\n' >> "$cls_repo/scripts/lane.sh"
    printf '# edit\n' >> "$cls_repo/scripts/pr-ready-audit.sh"
    printf '# edit\n' >> "$cls_repo/scripts/pr-review-parse.py"
    printf '# edit\n' >> "$cls_repo/.github/scripts/test-pr-ready-audit.sh"
    printf '#!/usr/bin/env bash\n' > "$cls_repo/scripts/helper.sh"
    chmod +x "$cls_repo/scripts/helper.sh"
    cls_git add scripts/lane.sh scripts/pr-ready-audit.sh scripts/pr-review-parse.py .github/scripts/test-pr-ready-audit.sh scripts/helper.sh
    cls_git commit -q -m "edit and add policy scripts"
    cls_check "policy-scripts" pull_request "$cls_base" "$(cls_git rev-parse HEAD)" 0 findings_only

    cls_git checkout -q -b b-self-cls "$cls_base"
    printf '# edit\n' >> "$cls_repo/.github/scripts/classify-ci-paths.sh"
    cls_git add .github/scripts/classify-ci-paths.sh
    cls_git commit -q -m "edit classifier"
    cls_check "classifier-self-edit" pull_request "$cls_base" "$(cls_git rev-parse HEAD)" 0 full

    cls_git checkout -q -b b-wf "$cls_base"
    printf '# edit\n' >> "$cls_repo/.github/workflows/ci.yml"
    cls_git add .github/workflows/ci.yml
    cls_git commit -q -m "edit workflow"
    cls_check "workflow-edit" pull_request "$cls_base" "$(cls_git rev-parse HEAD)" 0 full

    cls_git checkout -q -b b-sym-script "$cls_base"
    ln -s ../src/main.rs "$cls_repo/scripts/evil.sh"
    cls_git add scripts/evil.sh
    cls_git commit -q -m "symlink script"
    cls_check "symlink-script" pull_request "$cls_base" "$(cls_git rev-parse HEAD)" 0 full

    cls_git checkout -q -b b-dotdot "$cls_base"
    printf 'x\n' > "$cls_repo/standards/a..b.md"
    cls_git add standards/a..b.md
    cls_git commit -q -m "dotdot doc"
    cls_check "dotdot-doc" pull_request "$cls_base" "$(cls_git rev-parse HEAD)" 0 full

    # 6. Nested subdirectory under findings/ or scripts/ -> full
    cls_git checkout -q -b b-sub "$cls_base"
    mkdir -p "$cls_repo/findings/sub"
    printf 'x\n' > "$cls_repo/findings/sub/P3_correctness_202612140002_nested.md"
    cls_git add findings/sub
    cls_git commit -q -m "nested finding"
    cls_check "nested-finding" pull_request "$cls_base" "$(cls_git rev-parse HEAD)" 0 full

    cls_git checkout -q -b b-sub-script "$cls_base"
    mkdir -p "$cls_repo/scripts/sub"
    printf '#!/usr/bin/env bash\n' > "$cls_repo/scripts/sub/nested.sh"
    cls_git add scripts/sub
    cls_git commit -q -m "nested script"
    cls_check "nested-script" pull_request "$cls_base" "$(cls_git rev-parse HEAD)" 0 full

    # 7. Mixed finding + src/ edit -> full
    cls_git checkout -q -b b-mixed "$h_add"
    printf '// change\n' >> "$cls_repo/src/main.rs"
    cls_git add src/main.rs
    cls_git commit -q -m "touch src"
    cls_check "mixed-finding-and-src" pull_request "$cls_base" "$(cls_git rev-parse HEAD)" 0 full

    # 8. Rename from src/ into findings/ -> full (decomposed by --no-renames)
    cls_git checkout -q -b b-ren "$cls_base"
    cls_git mv src/main.rs findings/P3_correctness_202612140003_renamed-src.md
    cls_git commit -q -m "rename into findings"
    cls_check "rename-into-findings" pull_request "$cls_base" "$(cls_git rev-parse HEAD)" 0 full

    # 9. Symlink or executable mode under findings/ -> full
    cls_git checkout -q -b b-sym "$cls_base"
    ln -s ../src/main.rs "$cls_repo/findings/P3_correctness_202612140004_symlink.md"
    cls_git add findings/P3_correctness_202612140004_symlink.md
    cls_git commit -q -m "symlink finding"
    cls_check "symlink-finding" pull_request "$cls_base" "$(cls_git rev-parse HEAD)" 0 full

    cls_git checkout -q -b b-exec "$cls_base"
    printf '#!/bin/sh\n' > "$cls_repo/findings/P3_correctness_202612140005_exec.md"
    chmod +x "$cls_repo/findings/P3_correctness_202612140005_exec.md"
    cls_git add findings/P3_correctness_202612140005_exec.md
    cls_git commit -q -m "exec finding"
    cls_check "exec-finding" pull_request "$cls_base" "$(cls_git rev-parse HEAD)" 0 full

    # 10. Synthetic merge commit: clean vs sneaking a src/ change
    cls_git checkout -q master
    printf '// master move\n' >> "$cls_repo/src/main.rs"
    cls_git add src/main.rs
    cls_git commit -q -m "master advances"
    cls_base2="$(cls_git rev-parse HEAD)"
    cls_git checkout -q --detach "$cls_base2"
    cls_git merge -q --no-ff --no-edit "$h_add"
    cls_check "synthetic-merge-clean" pull_request "$cls_base2" "$h_add" 0 findings_only

    cls_git checkout -q --detach "$cls_base2"
    cls_git merge -q --no-ff --no-commit "$h_add" >/dev/null 2>&1
    printf '// sneaky\n' >> "$cls_repo/src/main.rs"
    cls_git add src/main.rs
    cls_git commit -q -m "sneaky merge"
    cls_check "synthetic-merge-sneaky" pull_request "$cls_base2" "$h_add" 0 full

    # 11. Synthetic merge when master moved past PR_BASE_SHA (HEAD^1 != PR_BASE_SHA)
    cls_git checkout -q master
    printf '// master move 2\n' >> "$cls_repo/src/main.rs"
    cls_git add src/main.rs
    cls_git commit -q -m "master advances again"
    cls_base3="$(cls_git rev-parse HEAD)"
    cls_git checkout -q --detach "$cls_base3"
    cls_git merge -q --no-ff --no-edit "$h_add"
    cls_check "synthetic-merge-moved-base-clean" pull_request "$cls_base2" "$h_add" 0 findings_only

    cls_git checkout -q --detach "$cls_base3"
    cls_git merge -q --no-ff --no-commit "$h_add" >/dev/null 2>&1
    printf '// sneaky on moved base\n' >> "$cls_repo/src/main.rs"
    cls_git add src/main.rs
    cls_git commit -q -m "sneaky moved-base merge"
    cls_check "synthetic-merge-moved-base-sneaky" pull_request "$cls_base2" "$h_add" 0 full

    # 12. Criss-cross merge history where PR reverts master's src/ edit -> full
    cls_git checkout -q -b cc-l "$cls_base"
    printf 'l\n' > "$cls_repo/findings/P3_correctness_202612140006_cc-l.md"
    cls_git add findings/P3_correctness_202612140006_cc-l.md
    cls_git commit -q -m "cc L"
    cc_l="$(cls_git rev-parse HEAD)"

    cls_git checkout -q -b cc-r "$cls_base"
    printf '// cc R\n' >> "$cls_repo/src/main.rs"
    cls_git add src/main.rs
    cls_git commit -q -m "cc R"
    cc_r="$(cls_git rev-parse HEAD)"

    cls_git checkout -q -b cc-base "$cc_l"
    cls_git merge -q --no-ff --no-edit "$cc_r"
    cc_base="$(cls_git rev-parse HEAD)"

    cls_git checkout -q -b cc-pr "$cc_r"
    cls_git merge -q --no-ff --no-edit "$cc_l"
    printf 'fn main() {}\n' > "$cls_repo/src/main.rs"
    printf 'pr\n' > "$cls_repo/findings/P3_correctness_202612140007_cc-pr.md"
    cls_git add src/main.rs findings/P3_correctness_202612140007_cc-pr.md
    cls_git commit -q -m "cc PR reverts src and adds finding"
    cc_pr="$(cls_git rev-parse HEAD)"
    cls_check "criss-cross-reverts-src" pull_request "$cc_base" "$cc_pr" 0 full

    # 13. Checkout mismatch (HEAD != PR_HEAD_SHA and not a 2-parent merge of PR_HEAD_SHA) -> full
    cls_git checkout -q "$cls_base"
    cls_check "head-mismatch-fail-closed" pull_request "$cls_base" "$h_add" 0 full

    # 14. Invalid or missing SHAs -> fail closed (exit 1)
    cls_check "missing-sha" pull_request "" "$h_add" 1 ""
    cls_check "bad-sha" pull_request "0000000000000000000000000000000000000000" "$h_add" 1 ""

    rm -rf "$cls_tmp"
  fi

  # C5 end-to-end fixture repo regression check: exercises the live c5_check_repo
  # path loop (reviews/findings/*, docs/internals/*, empty src/*.rs) and the live
  # c5_scan_retired_markers invocation (clean, retired pointer, unreadable file).
  c5_repo="$(mktemp -d)"
  git_c5() { env -u GIT_DIR -u GIT_WORK_TREE -u GIT_INDEX_FILE -u GIT_COMMON_DIR git -C "$c5_repo" "$@"; }
  git_c5 init -q
  mkdir -p "$c5_repo/src" "$c5_repo/docs/internals" "$c5_repo/reviews/findings"
  printf '%s\n' '//! Regular module documentation.' > "$c5_repo/src/lib.rs"
  git_c5 add src/lib.rs

  c5_probe() {  # c5_probe <label> <want:pass|fail> <substr>
    local label="$1" want="$2" needle="$3" status=0 out=''
    out="$( unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_COMMON_DIR; failed=0; c5_check_repo "$c5_repo" 2>&1; exit "$failed" )" || status=$?
    if [[ "$want" == pass ]]; then
      (( status == 0 )) || error "C5 fixture ($label) unexpectedly failed (status=$status): ${out//$'\n'/ | }"
    else
      (( status != 0 )) && [[ "$out" == *"$needle"* ]] \
        || error "C5 fixture ($label) did not refuse with '$needle' (status=$status): ${out//$'\n'/ | }"
    fi
  }

  c5_probe "clean-repo" pass ""

  printf '%s\n' '# stale' > "$c5_repo/docs/internals/stale.md"
  git_c5 add docs/internals/stale.md
  c5_probe "docs-internals-path" fail "docs/internals/ was retired"
  git_c5 rm -qf docs/internals/stale.md

  printf '%s\n' '# old' > "$c5_repo/reviews/findings/old.md"
  git_c5 add reviews/findings/old.md
  c5_probe "reviews-findings-path" fail "reviews/findings/ was moved"
  git_c5 rm -qf reviews/findings/old.md

  printf '%s\n' '//! Extended notes: `docs/internals/lib.md`' > "$c5_repo/src/lib.rs"
  c5_probe "live-retired-marker" fail 'retired `//! Extended notes:` pointer'

  rm -f "$c5_repo/src/lib.rs"
  c5_probe "live-grep-read-error" fail "grep exited "

  git_c5 rm -qf src/lib.rs
  printf '%s\n' 'readme' > "$c5_repo/README.md"
  git_c5 add README.md
  c5_probe "no-tracked-src-rs" fail "found no tracked src/*.rs files"

  rm -rf "$c5_repo"

  # --- C8. AGENTS.md stays in sync with CLAUDE.md (or is a thin pointer) -----
  if [[ -f AGENTS.md && -f CLAUDE.md ]]; then
    python3 - <<'PY' || error "C8: AGENTS.md drifted from CLAUDE.md"
import pathlib, sys

agents = pathlib.Path("AGENTS.md").read_text().splitlines()
claude = pathlib.Path("CLAUDE.md").read_text().splitlines()

# Accept either a thin pointer (<= 15 lines referencing CLAUDE.md) or
# exact parity except lines 1 and 3 (title and CLI intro).
if len(agents) <= 15 and any("CLAUDE.md" in line for line in agents):
    sys.exit(0)
if len(agents) != len(claude):
    print(f"AGENTS.md has {len(agents)} lines vs CLAUDE.md {len(claude)} lines", file=sys.stderr)
    sys.exit(1)
diffs = [i + 1 for i, (a, c) in enumerate(zip(agents, claude)) if a != c]
bad = [ln for ln in diffs if ln not in (1, 3)]
if bad:
    print(f"AGENTS.md and CLAUDE.md differ outside lines 1 and 3 at lines: {bad}", file=sys.stderr)
    sys.exit(1)
PY
  fi

  # --- C9. standards/SWEEP.md table integrity --------------------------------
  if [[ -f standards/SWEEP.md ]]; then
    python3 - <<'PY' || error "C9: standards/SWEEP.md failed integrity check"
import pathlib, re, sys

text = pathlib.Path("standards/SWEEP.md").read_text()
queue = []
swept = []
in_swept = False
errors = []

for lineno, line in enumerate(text.splitlines(), 1):
    if line.startswith("## Swept files"):
        in_swept = True
        continue
    if line.startswith("## ") and not line.startswith("## Swept files"):
        in_swept = False
    if not in_swept:
        m = re.match(r"^- row \d+:\s+`([^`]+)`", line)
        if m:
            queue.append((lineno, m.group(1)))
    else:
        m = re.match(r"^\|\s*`([^`]+)`\s*\|\s*([^|]+?)\s*\|\s*(\d{4}-\d{2}-\d{2})\s*\|$", line)
        if m:
            path, commit_col, _date = m.group(1), m.group(2).strip(), m.group(3)
            swept.append((lineno, path, commit_col))

if len(swept) < 50:
    errors.append(f"domain check failed: expected >= 50 swept rows, found {len(swept)}")

seen_q = set()
for lineno, p in queue:
    if not pathlib.Path(p).is_file():
        errors.append(f"SWEEP.md:{lineno} queue path does not exist: {p}")
    if p in seen_q:
        errors.append(f"SWEEP.md:{lineno} duplicate queue path: {p}")
    seen_q.add(p)

seen_s = set()
for lineno, p, commit_col in swept:
    if not pathlib.Path(p).is_file():
        errors.append(f"SWEEP.md:{lineno} swept path does not exist: {p}")
    if p in seen_s:
        errors.append(f"SWEEP.md:{lineno} duplicate swept path: {p}")
    seen_s.add(p)
    if not re.fullmatch(r"`[0-9a-f]{7,40}`", commit_col):
        errors.append(f"SWEEP.md:{lineno} swept row `{p}` has non-SHA commit cell: {commit_col!r}")

overlap = sorted(seen_q & seen_s)
if overlap:
    errors.append(f"SWEEP.md paths listed in both queue and swept tables: {overlap}")

if errors:
    for e in errors:
        print(e, file=sys.stderr)
    sys.exit(1)
PY
  else
    error "C9: standards/SWEEP.md is missing"
  fi

  # --- C10. PR template, 8-category/13-prefix parity, and findings/ schema ---
  python3 - <<'PY' || error "C10: PR template, vocabulary parity, or findings schema failed"
import ast, pathlib, re, subprocess, sys, tempfile

errors = []
canonical_cats = {
    "correctness",
    "crash-consistency",
    "liveness",
    "security-trust",
    "compatibility",
    "performance",
    "portability",
    "docs-contract",
}
canonical_prefixes = {
    "feature",
    "refactor",
    "docs",
    "standards",
    "ci",
    "gate",
    "findings",
    "fix-P0",
    "fix-P1",
    "fix-P2",
    "bulk-fix-P2",
    "fix-P3",
    "bulk-fix-P3",
}

# 1. Live PR template passes the live validate-pr-body.sh validator.
tpl_bytes = pathlib.Path(".github/pull_request_template.md").read_text()
tpl_check = subprocess.run(
    ["bash", ".github/scripts/validate-pr-body.sh", "docs: validate pull request template"],
    input=tpl_bytes,
    capture_output=True,
    text=True,
)
if tpl_check.returncode != 0:
    errors.append(f".github/pull_request_template.md failed validate-pr-body.sh: {tpl_check.stderr.strip()}")

# 2. Executable + structural 8-category parity across all five policy & review scripts.
body_prefix = (
    "## Summary\n\nSummary.\n\n"
    "## Scope\n\nScope.\n\n"
    "## Validation\n\nValidation.\n\n"
    "## Review evidence\n\nEvidence.\n\n"
    "## Risk and rollback\n\nRisk.\n\n"
    "## Review finding ledger\n\n"
    "| ID | Severity | Reviewed SHA / location | Failure sequence | Provenance | Category | First bad / prior ID | Regression or documented guard | Disposition |\n"
    "|---|---|---|---|---|---|---|---|---|\n"
)
for cat in sorted(canonical_cats):
    body = (
        body_prefix
        + f"| C10-CAT-CHECK | P2 | 0123456789abcdef0123456789abcdef01234567 / src/lib.rs:1 | input -> output fails | pre_existing | {cat} | — | unit test | fixed |\n"
    )
    r = subprocess.run(
        ["bash", ".github/scripts/validate-pr-body.sh", "fix: check category"],
        input=body,
        capture_output=True,
        text=True,
    )
    if r.returncode != 0:
        errors.append(f"validate-pr-body.sh rejected canonical category {cat!r}: {r.stderr.strip()}")
bad_body = (
    body_prefix
    + "| C10-CAT-CHECK | P2 | 0123456789abcdef0123456789abcdef01234567 / src/lib.rs:1 | input -> output fails | pre_existing | bogus-category | — | unit test | fixed |\n"
)
r_bad_body = subprocess.run(
    ["bash", ".github/scripts/validate-pr-body.sh", "fix: check category"],
    input=bad_body,
    capture_output=True,
    text=True,
)
if r_bad_body.returncode == 0:
    errors.append("validate-pr-body.sh accepted bogus category 'bogus-category'")

for cat in sorted(canonical_cats):
    r = subprocess.run(
        ["bash", ".github/scripts/validate-pr-branch.sh", f"fix-P2/{cat}_example-check"],
        capture_output=True,
        text=True,
    )
    if r.returncode != 0:
        errors.append(f"validate-pr-branch.sh rejected canonical category {cat!r}: {r.stderr.strip()}")
r_bad_branch_cat = subprocess.run(
    ["bash", ".github/scripts/validate-pr-branch.sh", "fix-P2/bogus-category_example-check"],
    capture_output=True,
    text=True,
)
if r_bad_branch_cat.returncode == 0:
    errors.append("validate-pr-branch.sh accepted bogus category 'bogus-category'")

non_sec_cats = sorted(canonical_cats - {"security-trust"})
r_lane_cats = subprocess.run(
    [
        "bash",
        "-c",
        'source scripts/lane.sh; for c in "$@"; do is_non_security_category "$c" || exit 1; done; '
        'if is_non_security_category security-trust; then exit 2; fi; '
        'if is_non_security_category bogus-category; then exit 3; fi',
        "_",
        *non_sec_cats,
    ],
    capture_output=True,
    text=True,
)
if r_lane_cats.returncode != 0:
    errors.append(f"scripts/lane.sh is_non_security_category parity failed (rc={r_lane_cats.returncode})")

parse_src = pathlib.Path("scripts/pr-review-parse.py").read_text()
parse_tree = ast.parse(parse_src)
parser_cats = None
for node in parse_tree.body:
    if isinstance(node, ast.Assign):
        for tgt in node.targets:
            if isinstance(tgt, ast.Name) and tgt.id == "CATEGORIES":
                if isinstance(node.value, ast.Call) and node.value.args:
                    parser_cats = set(ast.literal_eval(node.value.args[0]))
if parser_cats != canonical_cats:
    errors.append(f"scripts/pr-review-parse.py CATEGORIES={parser_cats!r} != {canonical_cats!r}")

classify_src = pathlib.Path(".github/scripts/classify-ci-paths.sh").read_text()
m_ci = re.search(r"finding_path_re='\^findings/P\[0-3\]_\(([^)]+)\)_", classify_src)
if not m_ci:
    errors.append(".github/scripts/classify-ci-paths.sh missing finding_path_re category group")
else:
    ci_cats = set(m_ci.group(1).split("|"))
    if ci_cats != canonical_cats:
        errors.append(f".github/scripts/classify-ci-paths.sh categories={ci_cats!r} != {canonical_cats!r}")

# 3. Structural + behavioral 13-prefix parity between validate-pr-branch.sh and scripts/lane.sh.
def expand_prefix_pattern(pat: str) -> set[str]:
    pat = pat.strip().rstrip("/*")
    if pat == "fix-P[0-3]":
        return {"fix-P0", "fix-P1", "fix-P2", "fix-P3"}
    if pat == "bulk-fix-P[23]":
        return {"bulk-fix-P2", "bulk-fix-P3"}
    return {pat}

lane_src = pathlib.Path("scripts/lane.sh").read_text()
m_lane_fn = re.search(r"lane_for\(\)\s*\{.*?esac", lane_src, re.S)
if not m_lane_fn:
    errors.append("scripts/lane.sh: could not locate lane_for() case block")
else:
    lane_prefixes = set()
    for ln in m_lane_fn.group(0).splitlines():
        m_arm = re.match(r"^\s*([A-Za-z0-9_/*|-]+)\)\s+echo\s+", ln)
        if m_arm:
            for alt in m_arm.group(1).split("|"):
                lane_prefixes |= expand_prefix_pattern(alt)
    if lane_prefixes != canonical_prefixes:
        errors.append(f"scripts/lane.sh lane_for prefixes={sorted(lane_prefixes)} != {sorted(canonical_prefixes)}")

branch_src = pathlib.Path(".github/scripts/validate-pr-branch.sh").read_text()
m_br_case = re.search(r'case "\$branch" in\n(.*?)\nesac', branch_src, re.S)
if not m_br_case:
    errors.append(".github/scripts/validate-pr-branch.sh: could not locate branch prefix case block")
else:
    val_prefixes = set()
    block_lines = m_br_case.group(1).splitlines()
    for idx, ln in enumerate(block_lines):
        m_arm = re.match(r"^\s*([A-Za-z0-9_\[\]/*|-]+)\)\s*$", ln)
        if not m_arm:
            continue
        # Skip arms whose body immediately calls fail (retired/disallowed prefixes).
        body_peek = "\n".join(block_lines[idx + 1 : idx + 6])
        if re.match(r"^\s*(?:#.*\n\s*)*fail\b", body_peek):
            continue
        for alt in m_arm.group(1).split("|"):
            if alt != "*":
                val_prefixes |= expand_prefix_pattern(alt)
    if val_prefixes != canonical_prefixes:
        errors.append(f"validate-pr-branch.sh accepted prefixes={sorted(val_prefixes)} != {sorted(canonical_prefixes)}")

sample_branches = [
    "feature/example-lane",
    "refactor/example-lane",
    "docs/example-lane",
    "standards/example-lane",
    "ci/example-lane",
    "gate/example-lane",
    "findings/example-lane",
    "fix-P0/correctness_example",
    "fix-P1/correctness_example",
    "fix-P2/correctness_example",
    "bulk-fix-P2/example-batch",
    "fix-P3/docs-contract_example",
    "bulk-fix-P3/docs-contract-batch",
]
for br in sample_branches:
    rv = subprocess.run(["bash", ".github/scripts/validate-pr-branch.sh", br], capture_output=True, text=True)
    if rv.returncode != 0:
        errors.append(f"validate-pr-branch.sh rejected canonical branch {br!r}: {rv.stderr.strip()}")
    rl = subprocess.run(["bash", "-c", 'source scripts/lane.sh; lane_for "$1" >/dev/null', "_", br], capture_output=True, text=True)
    if rl.returncode != 0:
        errors.append(f"scripts/lane.sh lane_for rejected canonical branch {br!r}: {rl.stderr.strip()}")
for bad_br in ["fix/retired", "bulk-fix-P0/nope", "bulk-fix-P1/nope", "unknown/nope"]:
    rv = subprocess.run(["bash", ".github/scripts/validate-pr-branch.sh", bad_br], capture_output=True, text=True)
    if rv.returncode == 0:
        errors.append(f"validate-pr-branch.sh accepted disallowed branch {bad_br!r}")
    rl = subprocess.run(["bash", "-c", 'source scripts/lane.sh; lane_for "$1" >/dev/null 2>&1', "_", bad_br], capture_output=True, text=True)
    if rl.returncode == 0:
        errors.append(f"scripts/lane.sh lane_for accepted disallowed branch {bad_br!r}")

# 4. Every findings/ file (except README.md and PROCESS.md) obeys canonical grammar,
#    frontmatter parity, and non-empty unique id — independent of backlog size.
fname_re = re.compile(
    r"^(P[0-3])_(correctness|crash-consistency|liveness|security-trust|compatibility|performance|portability|docs-contract)_(\d{12})_([a-z0-9-]+)\.md$"
)
required_keys = {"id", "severity", "disposition", "category", "pr", "reviewed_sha", "location", "provenance", "first_bad", "guard"}

def validate_findings_dir(findings_dir: pathlib.Path) -> list[str]:
    errs = []
    if not findings_dir.is_dir():
        return [f"{findings_dir}: missing findings directory"]
    finding_files = sorted(
        fp for fp in findings_dir.glob("*.md")
        if fp.name not in ("README.md", "PROCESS.md")
    )
    seen_ids = {}
    for fp in finding_files:
        m = fname_re.match(fp.name)
        if not m:
            errs.append(f"findings/{fp.name}: filename does not match canonical grammar")
            continue
        file_sev, file_cat = m.group(1), m.group(2)
        lines = [ln.rstrip("\r") for ln in fp.read_text().splitlines()]
        if not lines or lines[0] != "---":
            errs.append(f"findings/{fp.name}: missing opening YAML frontmatter ---")
            continue
        try:
            end = lines.index("---", 1)
        except ValueError:
            errs.append(f"findings/{fp.name}: missing closing YAML frontmatter ---")
            continue
        fm = {}
        id_count = 0
        for ln in lines[1:end]:
            if not ln.strip() or ln.lstrip().startswith("#"):
                continue
            if re.match(r"^id[ \t]*:", ln):
                id_count += 1
            km = re.match(r"^([a-z_]+)[ \t]*:\s*(.*)$", ln)
            if km:
                k, v = km.group(1), km.group(2).strip()
                fm[k] = v
        if id_count != 1:
            errs.append(f"findings/{fp.name}: expected 1 id: field, found {id_count}")
        missing_k = sorted(required_keys - set(fm))
        if missing_k:
            errs.append(f"findings/{fp.name}: missing frontmatter keys {missing_k}")
        if fm.get("severity") != file_sev:
            errs.append(f"findings/{fp.name}: severity {fm.get('severity')!r} != filename {file_sev!r}")
        if fm.get("category") != file_cat:
            errs.append(f"findings/{fp.name}: category {fm.get('category')!r} != filename {file_cat!r}")
        fid = fm.get("id", "").strip()
        if not fid:
            errs.append(f"findings/{fp.name}: empty id: field")
        else:
            if fid in seen_ids:
                errs.append(f"findings/{fp.name}: duplicate id {fid!r} (also in {seen_ids[fid]})")
            seen_ids[fid] = fp.name
    return errs

errors.extend(validate_findings_dir(pathlib.Path("findings")))

# Self-test validate_findings_dir independently of live backlog size (proves <50 and 0 work,
# and proves empty/duplicate IDs fail closed).
with tempfile.TemporaryDirectory() as td:
    tdir = pathlib.Path(td)
    if validate_findings_dir(tdir):
        errors.append("validate_findings_dir self-test: empty backlog must pass")
    good_fm = (
        "---\n"
        "id: TEST-ONE\n"
        "severity: P2\n"
        "disposition: deferred\n"
        "category: correctness\n"
        "pr: 1\n"
        "reviewed_sha: 0123456789abcdef0123456789abcdef01234567\n"
        "location: src/lib.rs:1\n"
        "provenance: pre_existing\n"
        "first_bad: —\n"
        "guard: unit test\n"
        "---\n"
    )
    f1 = tdir / "P2_correctness_202612270001_first-case.md"
    f1.write_text(good_fm)
    if validate_findings_dir(tdir):
        errors.append("validate_findings_dir self-test: single valid finding must pass")
    f2 = tdir / "P2_correctness_202612270002_dup-case.md"
    f2.write_text(good_fm)
    dup_errs = validate_findings_dir(tdir)
    if not any("duplicate id" in e for e in dup_errs):
        errors.append(f"validate_findings_dir self-test: duplicate id not caught ({dup_errs})")
    f2.write_text(good_fm.replace("id: TEST-ONE", "id:"))
    empty_errs = validate_findings_dir(tdir)
    if not any("empty id:" in e for e in empty_errs):
        errors.append(f"validate_findings_dir self-test: empty id not caught ({empty_errs})")
    f2.write_text(good_fm.replace("id: TEST-ONE", "id: TEST-TWO\nid : SECOND"))
    spaced_id_errs = validate_findings_dir(tdir)
    if not any("expected 1 id: field, found 2" in e for e in spaced_id_errs):
        errors.append(f"validate_findings_dir self-test: spaced second id not caught ({spaced_id_errs})")

if errors:
    for e in errors[:25]:
        print(e, file=sys.stderr)
    sys.exit(1)
PY

  # --- C11. scripts/classify-delegation.sh fixture suite ---------------------
  del_script="$root/scripts/classify-delegation.sh"
  if [[ ! -x "$del_script" ]]; then
    error "C11: missing executable $del_script"
  else
    del_tmp="$(mktemp -d)"
    del_repo="$del_tmp/repo"
    del_git() {
      env -u GIT_DIR -u GIT_WORK_TREE -u GIT_INDEX_FILE \
        GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_SYSTEM=/dev/null \
        git -C "$del_repo" "$@"
    }
    env -u GIT_DIR -u GIT_WORK_TREE -u GIT_INDEX_FILE \
      GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_SYSTEM=/dev/null \
      git init -q -b master "$del_repo"
    del_git config user.email ci@upstroke.local
    del_git config user.name "upstroke CI"
    del_git config commit.gpgsign false
    mkdir -p "$del_repo/src/util" "$del_repo/src/effects" "$del_repo/scripts" "$del_repo/.github/workflows"
    printf 'fn ok() {}\n' > "$del_repo/src/util/terminal.rs"
    printf 'fn test() {}\n' > "$del_repo/src/effects/tests.rs"
    printf '#!/usr/bin/env bash\n' > "$del_repo/scripts/lane.sh"
    printf 'name: CI\n' > "$del_repo/.github/workflows/ci.yml"
    printf '# CLAUDE\n' > "$del_repo/CLAUDE.md"
    printf '# MAINTAINING\n' > "$del_repo/MAINTAINING.md"
    printf 'allow = true\n' > "$del_repo/clippy.toml"
    printf 'edition = "2024"\n' > "$del_repo/rustfmt.toml"
    printf 'edition = "2024"\n' > "$del_repo/.rustfmt.toml"
    del_git add .
    del_git commit -q -m "seed"
    del_base="$(del_git rev-parse HEAD)"

    del_expect() {
      local label="$1" want_rc="$2" want_sub="$3" head_sha="$4" got_rc=0 got_out=""
      got_out="$(env -u GIT_DIR -u GIT_WORK_TREE -u GIT_INDEX_FILE "$BASH" "$del_script" --repo "$del_repo" --base "$del_base" --head "$head_sha" 2>&1)" || got_rc=$?
      if (( got_rc != want_rc )); then
        error "C11 [$label]: exit $got_rc, want $want_rc (out: $got_out)"
      elif [[ -n "$want_sub" && "$got_out" != *"$want_sub"* ]]; then
        error "C11 [$label]: output missing '$want_sub' (out: $got_out)"
      fi
    }

    del_git checkout -q -b b-subject "$del_base"
    printf '// regression test\n' >> "$del_repo/src/util/terminal.rs"
    del_git commit -qam "subject change"
    del_expect "subject-only" 0 "SUBJECT_ONLY" "$(del_git rev-parse HEAD)"

    for pair in \
      "first-limb-workflow|.github/workflows/ci.yml|first-limb:instrument" \
      "first-limb-scripts|scripts/lane.sh|first-limb:instrument" \
      "first-limb-effects|src/effects/tests.rs|first-limb:instrument" \
      "first-limb-clippy|clippy.toml|first-limb:instrument" \
      "first-limb-rustfmt|rustfmt.toml|first-limb:instrument" \
      "first-limb-dot-rustfmt|.rustfmt.toml|first-limb:instrument" \
      "second-limb-claude|CLAUDE.md|second-limb:policy-rule" \
      "second-limb-maintaining|MAINTAINING.md|second-limb:policy-rule"
    do
      IFS='|' read -r lbl rel want_kind <<< "$pair"
      del_git checkout -q -b "b-$lbl" "$del_base"
      printf '# touched\n' >> "$del_repo/$rel"
      del_git commit -qam "$lbl"
      del_expect "$lbl" 2 "$want_kind" "$(del_git rev-parse HEAD)"
    done

    del_expect "bad-sha-fail-closed" 1 "cannot resolve head commit" "0000000000000000000000000000000000000000"

    # --paths-file framing tests: NUL-delimited input must fail closed without -z
    # and classify instruments cleanly with -z.
    nul_rc=0
    nul_out="$(printf 'Cargo.toml\0scripts/lane.sh\0' | "$BASH" "$del_script" --paths-file /dev/stdin 2>&1)" || nul_rc=$?
    if (( nul_rc != 1 )) || [[ "$nul_out" != *"NUL byte"* ]]; then
      error "C11 [paths-file-nul-rejected]: exit $nul_rc, want 1 with 'NUL byte' (out: $nul_out)"
    fi

    nul_ok_rc=0
    nul_ok_out="$(printf 'Cargo.toml\0scripts/lane.sh\0' | "$BASH" "$del_script" --paths-file /dev/stdin -z 2>&1)" || nul_ok_rc=$?
    if (( nul_ok_rc != 2 )) || [[ "$nul_ok_out" != *"first-limb:instrument"* ]]; then
      error "C11 [paths-file-nul-accepted]: exit $nul_ok_rc, want 2 with 'first-limb:instrument' (out: $nul_ok_out)"
    fi

    nul_mismatch_rc=0
    nul_mismatch_out="$(printf 'src/lib.rs\nCargo.toml\n' | "$BASH" "$del_script" --paths-file /dev/stdin -z 2>&1)" || nul_mismatch_rc=$?
    if (( nul_mismatch_rc != 1 )) || [[ "$nul_mismatch_out" != *"unterminated record"* ]]; then
      error "C11 [paths-file-nul-unterminated-rejected]: exit $nul_mismatch_rc, want 1 with 'unterminated record' (out: $nul_mismatch_out)"
    fi

    rm -rf "$del_tmp"
  fi
fi

if (( failed )); then
  echo "documentation consistency fixtures: FAIL (errors: $failed)" >&2
  exit 1
fi
echo "documentation consistency fixtures: PASS"
