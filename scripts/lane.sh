#!/usr/bin/env bash
# lane.sh: the branch prefix -> lane -> (review lenses, effort, must-fix severities) table, defined once.
#
# SOURCE THIS FILE; DO NOT RUN IT. It defines eight functions and does nothing else: no `set`, no
# `trap`, no work at load. A caller's `set -e`, `set -u` and `pipefail` are whatever the caller
# chose, and sourcing this changes none of them.
#
# WHY THE TABLE IS IN A FILE OF ITS OWN. The lane a pull request is audited in was derived from its
# branch prefix in three places -- scripts/pr-ready-audit.sh's `lane_for`/`must_fix_for`, and a copy
# each in the box's review-poller.sh and make-fix-brief.sh -- and the three disagreed with each other
# and with the vocabulary .github/scripts/validate-pr-branch.sh enforces. All three read
# `codex/findings-p3-*`, `codex/findings-*` and a catch-all; the vocabulary has thirteen prefixes and
# none of them is `codex/`. Every prefix in it therefore fell into the catch-all, which is the most
# expensive review and the loosest fix set, and nothing said so. One table, sourced by each of them,
# is what stops the three drifting apart again.
#
# AN UNKNOWN PREFIX IS A REFUSAL AND NEVER A DEFAULT LANE. That catch-all is the defect, not a
# convenience: a branch nobody had thought about was silently given `max` effort and a P0-P1 fix
# set. `lane_for` exits non-zero on a name outside the vocabulary and prints the table, so a caller
# that forgets to check gets no lane at all rather than the loosest one.
#
#   prefix                     lane           lenses                 review effort                    must fix before ready
#   -------------------------  -------------  ---------------------  -------------------------------  ---------------------
#   feature/<slug>             feature        frontier + regression  max                              P0-P1 (+ security-trust P2)
#   refactor/<slug>            refactor       frontier               max                              P0-P1 (+ security-trust P2)
#   ci/<slug>                  ci             frontier               max                              P0-P1 (+ security-trust P2)
#   gate/<slug>                gate           frontier               max                              P0-P1 (+ security-trust P2)
#   standards/<slug>           standards      frontier               high                             P0-P2
#   docs/<slug>                docs           frontier               low                              P0-P1 (+ security-trust P2)
#   findings/<slug>            findings       frontier               low                              P0-P1 (+ security-trust P2)
#   fix-P0/<category>_<desc>   fix-p0p1       frontier               max                              P0-P1 (+ security-trust P2)
#   fix-P1/<category>_<desc>   fix-p0p1       frontier               max                              P0-P1 (+ security-trust P2)
#   fix-P2/<category>_<desc>   fix-p2         frontier               high                             P0-P2
#   bulk-fix-P2/<slug>         bulk-fix-p2    frontier               max                              P0-P2
#   fix-P3/<category>_<desc>   fix-p3         frontier               by category: docs-contract low,  P0-P2, plus the P3
#   bulk-fix-P3/<slug>         fix-p3         frontier                 every other category max         rule below
#
# A `findings/` pull request touches findings/ and nothing else, which is what makes its
# `low` review safe -- the limit is enforced by validate-pr-branch.sh and not here. THE REVIEW OF A
# `findings/` BRANCH ASKS ONE QUESTION: whether any finding it files duplicates one already filed.
# That is the review's brief rather than an effort level, so it is stated here and carried by the
# script that writes the brief; `effort_for findings` answers `low` and nothing more.
#
# THE P3 RULE (owner, 2026-09-08). A P3 lane is ready when its review carries no P0, P1 or P2 and
# three P3s or fewer -- and a P3 carrying a failing test, reproduction or mutation witness is fixed
# whatever the count (MAINTAINING.md step 5), so the tolerance is three UNWITNESSED P3s. It replaces
# "ready only on a PASS", which could only ever be reached by looping reviews. It is a count and not
# a severity, so it is not in `must_fix_for`'s answer; scripts/pr-ready-audit.sh applies it to the
# `fix-p3` lane and is the only place it is applied.
#
# ELEVEN LANES, ONE PER ROW. `fix-P0/` and `fix-P1/` share a row and so share the lane `fix-p0p1`;
# `fix-P3/` and `bulk-fix-P3/` share a row and so share `fix-p3`. Thirteen prefixes, eleven lanes,
# eleven `lane:*` labels.
#
# A LANE LABEL IS AN OUTPUT AND NEVER AN INPUT. Nothing here reads a label, and nothing that sources
# this may read one to decide effort or must-fix: a label is not bound to a commit, so editing one
# would otherwise change which gates apply to a merge.

# lane_for <branch>: the lane, from the prefix and nothing else. Non-zero, with the table on stderr,
# for a branch outside the vocabulary.
lane_for() {
  case "${1:-}" in
    feature/*)              echo feature ;;
    refactor/*)             echo refactor ;;
    ci/*)                   echo ci ;;
    gate/*)                 echo gate ;;
    standards/*)            echo standards ;;
    docs/*)                 echo docs ;;
    findings/*)             echo findings ;;
    fix-P0/*|fix-P1/*)      echo fix-p0p1 ;;
    fix-P2/*)               echo fix-p2 ;;
    bulk-fix-P2/*)          echo bulk-fix-p2 ;;
    fix-P3/*|bulk-fix-P3/*) echo fix-p3 ;;
    *)
      echo "lane: '${1:-}' is not a known branch prefix, so it has no lane." >&2
      lane_vocabulary
      return 1
      ;;
  esac
}

# lane_list: the eleven lanes, one per line, in table order. The label list and both label
# reconciliation loops in scripts/pr-ready-audit.sh are driven from this, because all three used to
# name the lanes by hand and all three had drifted from the table by the time anyone looked.
lane_list() {
  echo feature
  echo refactor
  echo ci
  echo gate
  echo standards
  echo docs
  echo findings
  echo fix-p0p1
  echo fix-p2
  echo bulk-fix-p2
  echo fix-p3
}

# must_fix_for <lane>: the severities that must be fixed before the pull request is ready, as a
# space-separated list, tested by the caller as `[[ " $must_fix " == *" $sev "* ]]`.
#
# This function returns the unconditional severity set alone (`P0 P1` vs `P0 P1 P2`). Category-
# conditional blocking -- specifically that every `security-trust` P2 is must-fix in every lane
# (owner, 2026-12-15) -- is enforced in `scripts/pr-ready-audit.sh`, so callers such as fix-brief
# generators must not read `P0 P1` here as permission to defer a `security-trust` P2.
#
# A LANE THIS DOES NOT KNOW IS NOT A LANE WITH NOTHING TO FIX IN IT. An empty must-fix set makes
# EVERY severity deferrable -- `[[ "  " == *" P1 "* ]]` is false -- which is the permissive answer,
# and the permissive answer has to be said rather than fallen into. Every lane `lane_for` returns is
# answered below; anything else is a caller that cannot be answered.
must_fix_for() {
  case "${1:-}" in
    feature|refactor|ci|gate|docs|findings|fix-p0p1) echo "P0 P1" ;;
    standards|fix-p2|bulk-fix-p2|fix-p3)             echo "P0 P1 P2" ;;
    *) return 1 ;;
  esac
}

# may_accept_for <lane>: the severities that may be recorded as `accepted-risk` and accepted with
# no manual read -- accepted only when the ledger row records the review's severity and matches any
# category the review recorded, with a findings/ file omitted ONLY for a P3 when both the review
# JSON and the ledger row classify the finding in one of the seven non-`security-trust` categories
# -- as a space-separated list, tested by the caller the way `must_fix_for`'s is:
# `[[ " $may_accept " == *" $sev "* ]]`.
#
# THE OWNER'S RULING OF 2026-11-13 (amended 2026-12-14 and 2026-12-15):
# - A P3, in every lane, recorded with `disposition: accepted-risk` in the pull request body's
#   ledger table, is accepted without the owner's read when its row records the review's severity
#   (and agrees with any category the review JSON records). When both the review JSON and the
#   ledger row classify that P3 in one of the seven non-`security-trust` categories, the ledger row
#   is the sole record and no file under `findings/` is required; uncategorised reviews,
#   `security-trust` findings, and `deferred` findings still require one file each.
# - A non-`security-trust` P2, in lanes whose `must_fix_for` is `P0 P1` (`feature`, `refactor`,
#   `ci`, `gate`, `docs`, `findings`, `fix-p0p1`), recorded with `disposition: accepted-risk`, is
#   accepted without the owner's read when BOTH the review JSON and the ledger row classify it in
#   one of the seven non-`security-trust` categories AND it is filed once under `findings/` (so
#   accepted P2s remain tracked in the open queue and release tech-debt sweep). An uncategorised
#   review P2 recorded `deferred` or `accepted-risk` still goes to MANUAL (owner's call), a
#   `security-trust` P2 is ALWAYS must-fix (`open-security-P2` in `P0 P1` lanes, `open-P2` in
#   `P0 P1 P2` lanes, regardless of disposition), and a P2 in a `P0 P1 P2` lane is still blocked
#   by `must_fix_for` (and excluded from `may_accept_for` here as defence in depth).
# - A `rejected` row is never answered here at all.
#
# THE TWO HARD RULES ARE APPLIED BEFORE THIS, and this answer does not reach past them: a finding
# carrying a failing test, reproduction or mutation witness, and a `MUST` deviation, are fixed
# whatever their severity (MAINTAINING.md step 5). scripts/pr-ready-audit.sh blocks both, and moves
# on to the next finding, before it ever asks this -- so a witnessed or `MUST` P2/P3 is never
# accepted here, and a caller that consulted this first would be accepting what step 5 says is
# fixed.
#
# A LANE THIS DOES NOT KNOW IS REFUSED, for `must_fix_for`'s reason turned round: an answer invented
# for a caller that cannot be answered is an acceptance nobody ruled on. Every lane `lane_for`
# returns is answered below; anything else is non-zero, and the audit blocks on it.
may_accept_for() {
  case "${1:-}" in
    feature|refactor|ci|gate|docs|findings|fix-p0p1) echo "P2 P3" ;;
    standards|fix-p2|bulk-fix-p2|fix-p3)             echo "P3" ;;
    *) return 1 ;;
  esac
}

# lenses_for <lane>: the default review lens passes for this lane, as a space-separated list
# (owner, 2026-12-15). `feature` runs both `frontier` and `regression`; the other ten lanes run a
# single `frontier` pass (extra lenses remain opt-in via `REVIEW_EXTRA_LENSES`). Unknown lanes are
# refused (non-zero). Note two deliberate limits: (1) `scripts/pr-ready-audit.sh` audits only the
# newest matching review comment and does not enforce multi-lens coverage (tracked in open finding
# `AUDIT-JUDGES-ONE-REVIEW-OF-SEVERAL-LENSES`), so whoever enqueues on a multi-lens lane verifies
# every required lens reported cleanly; (2) external box drivers (`review-three.sh`) deliberately
# mirror this table statically rather than sourcing `scripts/lane.sh` from an untrusted pull
# request checkout, and fail closed to `frontier regression` on unknown prefixes or lookup failure.
lenses_for() {
  case "${1:-}" in
    feature)
      echo "frontier regression" ;;
    refactor|ci|gate|standards|docs|findings|fix-p0p1|fix-p2|bulk-fix-p2|fix-p3)
      echo "frontier" ;;
    *) return 1 ;;
  esac
}

# effort_for <lane> [branch]: the effort the frontier review is run at.
#
# THE BRANCH IS OPTIONAL AND IS CONSULTED FOR ONE LANE. Every other lane is answered from the lane
# alone, so `effort_for "$lane"` stays true for them; `fix-p3` is the one row whose effort the table
# makes a function of the NAME rather than of the lane, because a P3 in `docs-contract` is a
# documentation contract and a P3 anywhere else is code.
#
# FAIL EXPENSIVE, NEVER CHEAP. `effort_for fix-p3` with no branch answers `max`. A caller that
# forgets to pass the branch must not be CHEAPENED into a low review by its own omission; the only
# way to reach `low` here is to name a branch that says `docs-contract`.
#
# THE CATEGORY IS THE ONE THE NAME BEGINS WITH, and it is one rule for both P3 prefixes.
# `fix-P3/` names always carry a category -- the grammar is `<category>_<desc>` -- and a
# `bulk-fix-P3/` slug is hyphen-joined words that may begin with one and may not:
#
#   fix-P3/docs-contract_stale-comment     docs-contract   low
#   fix-P3/correctness_a-bad-thing         correctness     max
#   bulk-fix-P3/docs-contract-sweep        docs-contract   low
#   bulk-fix-P3/misc-cleanup               none            max
#
# THE CATEGORY ENDS AT A WORD BOUNDARY -- a `_`, a `-`, or the end of the name -- and not at an
# arbitrary byte. `<slug>` is lower-case words joined by single hyphens, so "begins with a category
# name" means its leading WORDS spell one: `bulk-fix-P3/docs-contract-sweep` begins with
# `docs-contract` and `bulk-fix-P3/docs-contractual-review` does not, it begins with the word
# `docs`. Matched as a bare byte prefix the second would take the cheap review off the back of a
# word nobody chose, and the cheap review is the answer that has to be earned.
#
# Only `docs-contract` is tested, because it is the only category the table treats differently: a
# name that begins with any of the other seven and a name that begins with none both answer `max`,
# and writing the seven out would be seven arms that change no answer. The eight are the ones
# .github/scripts/validate-pr-branch.sh, .github/scripts/validate-pr-body.sh, and
# scripts/pr-review-parse.py already share -- `correctness`, `crash-consistency`, `security-trust`,
# `portability`, `liveness`, `performance`, `compatibility`, `docs-contract` -- all four files must
# move together; each of them says so.
effort_for() {
  local lane="${1:-}" branch="${2:-}" rest
  case "$lane" in
    feature|refactor|ci|gate|fix-p0p1|bulk-fix-p2) echo max ;;
    standards|fix-p2)                              echo high ;;
    docs|findings)                                 echo low ;;
    fix-p3)
      if [[ -z "$branch" ]]; then
        echo max
        return 0
      fi
      rest="${branch#*/}"
      case "$rest" in
        docs-contract|docs-contract_*|docs-contract-*) echo low ;;
        *) echo max ;;
      esac
      ;;
    *) return 1 ;;
  esac
}

# is_non_security_category <category>: exits 0 iff CATEGORY is one of the seven canonical
# non-`security-trust` categories above, and 1 for `security-trust`, empty, or anything outside
# the closed vocabulary (failing closed). Used by scripts/pr-ready-audit.sh so the category list
# stays anchored here beside `effort_for` rather than copied into the audit.
is_non_security_category() {
  case "${1:-}" in
    correctness|crash-consistency|portability|liveness|performance|compatibility|docs-contract)
      return 0 ;;
    *) return 1 ;;
  esac
}

# lane_vocabulary: the thirteen prefixes and what each one is audited as, on stderr. Printed by
# `lane_for`'s refusal, because a name outside the vocabulary is usually a name nobody has written
# down rather than a typo, and the answer is the table.
lane_vocabulary() {
  printf '%s\n' >&2 \
    "  the branch prefixes, and the lane each one is audited in:" \
    "" \
    "    feature/<slug>             feature      lenses frontier+regression  review max   fix P0-P1 (+ security-trust P2)" \
    "    refactor/<slug>            refactor     lenses frontier             review max   fix P0-P1 (+ security-trust P2)" \
    "    ci/<slug>                  ci           lenses frontier             review max   fix P0-P1 (+ security-trust P2)" \
    "    gate/<slug>                gate         lenses frontier             review max   fix P0-P1 (+ security-trust P2)" \
    "    standards/<slug>           standards    lenses frontier             review high  fix P0-P2" \
    "    docs/<slug>                docs         lenses frontier             review low   fix P0-P1 (+ security-trust P2)" \
    "    findings/<slug>            findings     lenses frontier             review low   fix P0-P1 (+ security-trust P2)" \
    "    fix-P0/<category>_<desc>   fix-p0p1     lenses frontier             review max   fix P0-P1 (+ security-trust P2)" \
    "    fix-P1/<category>_<desc>   fix-p0p1     lenses frontier             review max   fix P0-P1 (+ security-trust P2)" \
    "    fix-P2/<category>_<desc>   fix-p2       lenses frontier             review high  fix P0-P2" \
    "    bulk-fix-P2/<slug>         bulk-fix-p2  lenses frontier             review max   fix P0-P2" \
    "    fix-P3/<category>_<desc>   fix-p3       lenses frontier             review by category, below" \
    "    bulk-fix-P3/<slug>         fix-p3       lenses frontier             review by category, below" \
    "" \
    "  A fix-P3 or bulk-fix-P3 name that BEGINS WITH the category docs-contract is reviewed at" \
    "  low effort; every other category, and a name carrying none, is reviewed at max. The" \
    "  category ends at a word boundary, so docs-contract-sweep begins with it and" \
    "  docs-contractual does not." \
    "" \
    "  Both P3 rows fix P0-P2, plus the P3 rule: a review carrying no P0, P1 or P2 and three" \
    "  UNWITNESSED P3s or fewer. A P3 carrying a witness is fixed whatever the count." \
    "" \
    "  There is no default lane. .github/scripts/validate-pr-branch.sh refuses a head branch" \
    "  outside this vocabulary, and MAINTAINING.md states the rule."
}
