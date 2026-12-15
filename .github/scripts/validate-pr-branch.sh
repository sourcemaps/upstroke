#!/usr/bin/env bash
# validate-pr-branch.sh <branch-name> [merge-base-findings [head-findings [range-findings
#                        [changed-paths [added-findings]]]]]
#
# Refuse a pull request whose head branch is not in the branch vocabulary.
#
# WHY A BRANCH NAME IS POLICY AND NOT TASTE. The prefix already decides two
# things that bind a merge: the effort the frontier review is run at and the
# severities the pull request must fix before it is ready. Both come from ONE
# table, scripts/lane.sh, which scripts/pr-ready-audit.sh and the review tooling
# each source; MAINTAINING.md states the rule. Until this validator existed
# every prefix outside two `codex/` shapes fell into a `feature` catch-all, so a
# branch nobody had thought about was silently assigned the most expensive
# review and the loosest fix set, and nothing said so. An unrecognised prefix
# must fail here rather than default; that refusal is the point of this file,
# and the vocabulary below is the part that has to stay true. The vocabulary
# here and the table there are the same thirteen prefixes and must stay so: a
# prefix this file admits and that table does not know has no lane at all.
#
# A lane:* label is an OUTPUT of that rule and never an input. Nothing may read
# a label to decide effort or must-fix: a label is not bound to a commit, so
# editing one would otherwise change which gates apply to a merge.
#
# THE VOCABULARY.
#
#   feature/<slug>                  new behaviour
#   refactor/<slug>                 behaviour-preserving change
#   docs/<slug>                     documentation only
#   standards/<slug>                a standards/ section, or a sweep under one
#   ci/<slug>                       gates, workflows, scripts/ and .github/
#   gate/<slug>                     a cumulative review-gate report
#   findings/<slug>                 findings/ alone: filing or curating
#   fix-P<n>/<category>_<desc>      exactly one finding, n in 0..3
#   bulk-fix-P<n>/<slug>            a batch of findings, n in 2..3
#
# <slug> and <desc> are lower-case words joined by single hyphens. <category>
# is one of the eight the finding filenames and validate-pr-body.sh use; the
# list is duplicated there and the two must move together.
#
# WHY THERE IS NO fix/ PREFIX. There was one, for "a bug that is not a filed
# finding", and it is retired. It was a second way to repair something, and the
# two disagreed about whether the repair was on the record: a fix-P*/ branch
# named the finding it closed, a fix/ branch named nothing and left the reviewer
# to work out what it was for. A bug worth a branch is worth a finding, so every
# repair now goes through fix-P<n>/ and the finding exists: filed by an earlier
# pull request, or filed by this one. Resolving the name across the whole pull
# request rather than at one end is what makes the second case work, and without
# it retiring fix/ would have forced one pull request to file a finding and a
# second to repair it.
#
# findings/<slug> IS NOT ITS REPLACEMENT. It is for a pull request that touches
# findings/ and nothing else: filing what a review produced, or curating
# what is already there. It repairs no code. A branch that files a finding AND
# repairs it is a fix-P<n>/ branch, because the repair is the half that binds a
# merge and it is the half the name has to declare.
#
# WHY fix-P*/ AND bulk-fix-P*/ ARE DIFFERENT PREFIXES. A fix-P*/ branch repairs
# exactly one finding and its name resolves to that finding's file, so the
# mapping is total and this validator checks it. A batch holds many findings and
# can name none of them. Sharing one prefix would leave the check guessing which
# shape it was looking at, so they are separated and each prefix's rule is
# exact. P0 and P1 never batch, which is why bulk-fix stops at P2.
#
# THE PER-FINDING BRANCH IS A LOCK. For P2 and P3 the fix is done on the
# per-finding branch and cherry-picked into the batch; the branch existing is
# what advertises that the finding is taken, so nothing else picks it up. Those
# branches are not expected to open a pull request, but they are validated here
# anyway because one may.
#
# THE FINDING IS LOOKED FOR ACROSS THE WHOLE PULL REQUEST, NOT AT ITS TWO ENDS.
# The claim a fix-P*/ name makes is "this pull request repairs that finding".
# The finding therefore has to have EXISTED somewhere in the pull request;
# requiring it at an endpoint is a different, stricter claim, and both endpoints
# refuse a pull request that is doing exactly the right thing:
#
#   The branch point alone fails the pull request that files its own finding.
#   With no fix/ prefix, a bug that was never filed has to become a finding
#   before it can have a branch name, and a branch-point-only rule means the
#   finding has to be on master before the branch exists: one pull request to
#   file it, a second to fix it.
#
#   The head alone fails the pull request that did its job. Repairing a finding
#   DELETES its file: master carries 69 such deletions. A fix-P*/ pull request
#   that has landed its repair has no finding file left in its own tree.
#
#   BOTH ENDPOINTS TOGETHER STILL FAIL THE ONE PULL REQUEST THE PREFIX EXISTS
#   FOR: one that files the finding in commit A and repairs it in commit B,
#   deleting the file as findings/README.md requires. The branch point
#   has no finding, the head has no finding, and the file existed only in
#   between. Keeping the file to get past the check is not the answer either:
#   that leaves finished work sitting in the outstanding queue, which the ledger
#   forbids.
#
# So the caller passes the MERGE-BASE tree, the head tree, and the pull
# request's own commits; this script judges the listings it is handed and goes
# looking for no finding of its own. Each listing is a file of finding
# filenames, one per line -- LF or CRLF, a carriage return being a line ending
# and never part of a name -- or a directory to list when running by hand. They
# are taken as one SET: a filename in more than one of them is one finding and
# not two, a name that resolves in any of them resolves, and a name that matches
# two distinct findings across them is still ambiguous and still refused.
#
# THE FIRST LISTING IS THE MERGE BASE AND NOT THE TARGET BRANCH'S CURRENT HEAD.
# Rooting it at the target's current head let master decide the verdict in the
# ordinary case: two findings sharing a description at the branch point, one
# repaired by the pull request and the same one independently deleted on master,
# and an ambiguous name that was refused at exit 1 before master moved CONFORMED
# at exit 0 after it -- same head, same diff. The merge base holds under that.
#
# THAT IS A DEFAULT AND NOT A GUARANTEE, AND THIS SCRIPT PROMISES NOTHING ABOUT
# AN UNCHANGED HEAD. The merge base itself moves when master absorbs a commit
# this branch also contains, and an ambiguous name can become unambiguous with
# no push to the branch. That is the RIGHT answer: whether a description picks
# out one finding or two is a property of the LEDGER, which other pull requests
# legitimately change, and this script answers "does this name resolve to
# exactly one filed finding" AGAINST THE LISTINGS IT IS HANDED AND AGAINST
# NOTHING ELSE.
#
# THOSE LISTINGS ARE NOT THE LEDGER AS IT STANDS, and calling them that
# overstates every verdict taken here. They are the pull request's three: the
# merge-base tree, the head tree, and its own commits. A finding the TARGET
# filed after the branch point is in none of them, on a synchronize and on the
# queue entry alike, because the tree of the commit being merged is never
# listed -- replayed on a queue merge whose target had added two
# same-description findings, the name conformed at exit 0 while the queue
# commit's own findings/ named 2 findings at exit 1. So the answer is
# the narrow one: the name resolved to exactly one filed finding in the
# listings handed over, at the moment they were built. It is not a statement
# about the head, it is not a statement about the ledger a merge lands on, and
# no way of choosing the boundary would make it either.
# .github/scripts/findings-in-range.sh states the whole argument.
#
# WHY ALL THREE AND NOT JUST THE PULL REQUEST'S COMMITS. A finding the pull
# request never touched appears in none of its commits, so the merge-base tree
# is needed. The head tree looks redundant next to merge-base + commits and very
# nearly is -- but it is what a listing built from per-commit DIFFS would miss
# for a finding that entered this branch through a merge rather than through a
# commit of its own. It costs one ls-tree, and the expensive failure of this
# rule is a FALSE REFUSAL of a legitimate branch.
#
#
# A DIRECTORY LISTING IS ANSWERED OUT OF GIT'S RECORDS AND NOT OUT OF THE
# CHECKOUT. This is the rule the last five rounds were spent arriving at, and it
# is worth stating before anything else it replaces.
#
# The other way in -- the three listings the workflow builds -- reads
# `git ls-tree` and has been right every round. The directory way in used to
# answer from the filesystem, with git as a cross-check, and every round found
# another spelling of the same disagreement: a committed symlink named like a
# finding that `-f` followed; a committed symlink AT findings that `-d`
# followed; the same two under core.symlinks=false, where git materialises a
# 120000 blob as a REGULAR FILE and `-L` has nothing left to see; a sparse
# checkout whose index records findings the working tree does not hold; a
# checkout `findings` renamed and replaced by a link with the index untouched;
# and a materialised link BEHIND another link, whose target text was read as a
# file listing and resolved a finding nobody has filed. Six shapes, one defect:
# the filesystem was being asked a question only the index can answer.
#
# So the directory input LOCATES the repository and the path within it, and
# then answers from `git ls-files -s` alone: which names exist, and what each
# one is. Nothing below reads `-d`, `-e`, `-L` or a glob for a path git records
# something about, and no materialised file's BYTES are read as a listing. The
# two ways in are now one code path from the index down, so the equivalence
# this gate claims holds by construction rather than by fixture.
#
# AND WHICH REPOSITORY'S RECORDS, WHICH IS A SEVENTH SHAPE AND NOT A SEVENTH
# DEFECT. Locating the repository lands in the DEEPEST work tree the path enters,
# and for an INITIALISED SUBMODULE that is the submodule's own: its index was
# read as this repository's ledger, while the superproject records the path at
# mode 160000 -- a GITLINK, and not a directory to descend into. The walk now
# continues out of a submodule into its superproject before anything is asked
# about the path, so a recorded type decides here exactly as 120000 already does.
# locate_listing states it and measures it.
#
# WHAT THAT COSTS, STATED PLAINLY. An UNTRACKED finding file inside a tracked
# findings/ no longer counts for the directory input: the ledger is what
# is committed, and a merge gate decides about commits and never about a work
# tree. A finding its author has written and not yet added is refused by a
# by-hand run, and the answer is `git add`. The disagreement this closes ran the
# other way -- an untracked twin beside a committed finding was exit 1 `names 2
# findings` through the directory and exit 0 `conforms` through the trees -- so
# the trade is one deliberate disagreement for none.
#
# AND WHAT IT LOOSENS, WHICH IS ONE CASE. Where git records a DIRECTORY at the
# listing path and the checkout holds a symlink or a file in its place, this
# used to refuse at exit 1 while the trees resolved the name at exit 0. It now
# RESOLVES, from the index, exactly as the trees do. That is a loosening and it
# is the point: the ledger is the index, the checkout is not the ledger, and the
# two ways in must not answer differently about one commit.
#
# THE FILESYSTEM IS STILL THE WHOLE OF THE EVIDENCE IN ONE PLACE: a listing with
# no repository over it, which is how this script is run against a scratch
# directory and how most of its fixtures run, and a path inside a work tree that
# git records nothing at, under OR ABOVE -- an ordinary untracked scratch
# directory, and the temporary files a caller builds the three listings in.
# A path git records nothing at BECAUSE A COMPONENT ABOVE IT IS A BLOB is not
# one of those: no index entry and no tree entry can be named by it, so it holds
# no finding, and that is what the trees say too.
#
# A REPOSITORY GIT CANNOT READ IS A REFUSAL AND NOT A REPOSITORY THAT IS NOT
# THERE. Reading the records means asking git "is this inside a work tree?", and
# that has three answers and not two: yes, no, and "I could not tell you".
# Collapsing the third into the second is how the filesystem fallback kept
# coming back: `.git/config` unreadable, discovery exiting 128, the status
# thrown away, and a materialised symlink conforming at exit 0 with nothing
# said. Only "there is no repository here" falls back to the filesystem.
#
# WHICH OF THE THREE IT IS, IS DECIDED BY EXIT STATUS AND NEVER BY THE WORDS GIT
# USED. Git's diagnostics quote the paths it was working on, and a path is the
# caller's to choose. A repository at `.../not a git repository - fixture` whose
# `.git/config` is unreadable fails discovery with `unable to access '.../not a
# git repository - fixture/.git/config': Permission denied`, a substring test
# for git's own no-repository sentence matched inside that PATHNAME, and the
# materialised symlink conformed at exit 0 once more with empty stderr. So
# discovery failing is only permission to judge by the filesystem where there is
# no repository for it to have failed ABOUT. That is asked as a second question,
# of `git rev-parse --resolve-git-dir`, which answers by exit status, reads no
# config, and so still says YES for the repository whose config it cannot read.
# A directory named `.git` holding nothing is not a repository to it, which is
# why the question is put to git rather than to `[[ -e ]]`: a stray `/tmp/.git`
# would otherwise turn every by-hand listing under /tmp red.
#
# AND "GIT SAID NO" IS ONLY AN ABSENCE WHERE THIS CAN SEE THERE WAS NOTHING TO
# READ. That test is now made at every level of the walk and for every shape a
# `.git` takes, because it was made for some of them and the ones it missed were
# each a round's P1: an unreadable `.git` FILE; an unreadable `.git` DIRECTORY;
# an unreadable `HEAD`, `objects` or `refs` inside a `.git` this can enter
# perfectly well; and -- last round -- a `.git` FILE that reads perfectly and
# names a gitdir behind an unsearchable `.git/worktrees`, where `[[ -d ]]` on
# the target could not tell an absent directory from one it was not allowed to
# look at, so the level was called empty. A `.git` file that names a gitdir and
# that git would not resolve is now unexaminable outright: git resolves a good
# one, so a refusal there is a repository this cannot read, never an absence.
#
# A NAME THAT CANNOT BE HELD ON A LINE IS NOT A FINDING. A newline is legal in a
# filename and is the separator every listing here is built from, so the one
# separator that cannot occur in a name -- NUL -- is what git is asked for and
# what is read back; nothing converts one into the other. A name carrying a
# newline is then dropped rather than split into two: it can match no
# P<n>_<category>_<timestamp>_<description>.md, so it is no finding and can make
# no other name ambiguous, and `git ls-tree` C-quotes it into a name that
# matches nothing in the tree listings either.
#
# With no listing at all only the grammar is checked, which is how the fixtures
# exercise it without a repository. With one listing, that listing alone is the
# set: a caller that has only the merge base gets the stricter rule and says so
# by passing only the merge base.
#
# A LISTING THIS SCRIPT CANNOT READ IS A REFUSAL AND NEVER AN EMPTY SET. An
# unreadable listing that read as "no findings here" would silently narrow the
# set, and narrowing it can turn a refusal into an acceptance: two findings match
# a description and the name is ambiguous, one listing goes unreadable, one match
# is left and the name "conforms". Read failures are propagated, separately from
# an ordinary no-match.
#
# A LISTING THIS SCRIPT CANNOT READ WITHOUT LOSING SOMETHING IS THE SAME
# REFUSAL. A file listing holding a NUL is not a listing: no filename can contain
# one, so it is a caller who wrote records where lines were asked for. `$(cat …)`
# DISCARDS a NUL rather than failing on it, concatenating the record after it
# onto the one before -- one twin stopped matching, and an ambiguous name
# conformed at exit 0 where the same two names LF-delimited refused it at exit 1.
#
# THERE IS NO EXEMPTION. Every head branch is in the vocabulary above: a name
# outside it is refused whoever opened the pull request and whatever its
# number. The rule shipped with a migration list of the pull requests that
# predated it -- accepted with a warning, entries only ever removed -- and that
# list is gone. It reached zero open pull requests, and the owner ruled on
# 2026-09-09 that every head branch conforms and there is no exemption path.
# The PR_NUMBER that carried a listed entry's identity, and the file it was
# matched against, went with it.
#
# THE findings/ LIMIT IS WHAT MAKES ITS CHEAP REVIEW SAFE. `findings/<slug>` is
# reviewed at low effort (scripts/lane.sh) because a pull request on it files or
# curates findings and repairs no code. That is a claim about the DIFF and not
# about the name, so the diff is checked: a `findings/` branch whose changed
# paths include anything outside `findings/` is refused, and the
# offending paths are named. Without it the prefix is a way to have code
# reviewed at the cheapest setting there is by choosing a branch name.
#
# AND EVERY FINDING IT FILES CARRIES A SEVERITY THE LADDER KNOWS. A file the
# pull request ADDS OR RENAMES under `findings/` whose name does not
# start `P0_`, `P1_`, `P2_` or `P3_`, or whose frontmatter `severity:` is
# outside P0-P3, is refused. Severity leads a finding's filename because the
# directory sorts worst-first (findings/README.md), the lane table reads
# the severity, and the audit's must-fix set is written in those four tokens; a
# fifth severity is a finding nothing can act on. THE DIRECTORY'S OWN TWO
# DOCUMENTS ARE THE ONE EXEMPTION: `findings/README.md` and `findings/PROCESS.md`,
# by exact path, are not findings, and a move of the whole directory adds or
# renames both of them along with every finding.
#
# ONLY WHAT THE DIFF ADDS OR RENAMES IS CHECKED, AND THAT IS THE WHOLE POINT.
# A rule over the directory as it stands would turn every open pull request red
# the day a badly named file landed on master -- including the pull request that
# was going to fix it. What a pull request may be held to is what it does.
#
# NEITHER INPUT IS BUILT HERE. This file runs git only through `git_probe`, and
# every call to it, directly or through `ledger_probe`, asks `rev-parse` or
# `ls-files`, so it takes no diff and reads no blob. Those calls are why, and
# not the rule for the lines below the AUDITED HELPERS END marker, stated further
# down: it lets a call to `git_probe` through whatever the call asks. That part
# of the file is read as any diff is read, with .github/scripts/test-pr-policy.sh
# linting it for the mistakes that would break the rule, beside the reading and
# not in place of it.
# .github/scripts/changed-in-range.sh builds both, the workflow calls it, the
# fixtures call it too, and they arrive here as LISTINGS read through
# `read_file` exactly as the three finding listings are.
# That is the precedent findings-in-range.sh set and the reason it exists.
#
#   changed-paths    one path per line, as `git diff --name-only` spells it.
#   added-findings   `<severity><TAB><path>` per file the diff adds or renames
#                    under findings/; `-` where the frontmatter carries
#                    no severity line.
#
# A LISTING THAT CANNOT BE READ IS A REFUSAL HERE TOO, and an EMPTY changed-path
# listing is a refusal for a `findings/` branch specifically: a pull request that
# changes nothing is not one that files or curates a finding, and "the list was
# empty" is the shape every false acceptance this file has given was wearing. An
# argument that is NOT GIVEN is a different thing from a listing that is empty --
# with no listings at all only the grammar is checked, which is how the fixtures
# and a by-hand run work -- and the workflow gives both.
#
# So this file answers the one narrow question it was written to answer: is the
# NAME in the vocabulary, does it resolve -- for a fix-P*/ name -- to exactly one
# filed finding in the listings handed over, and is what the pull request DID
# what its prefix claims. Nothing else about the pull request carrying that name
# is read here.
#
# EVERY FALSE ACCEPTANCE THIS FILE HAS GIVEN WAS A FAILED PROBE ANSWERED AS AN
# ABSENCE, AND THAT IS WHY THERE IS NOW EXACTLY ONE WAY OUT OF IT. Six review
# rounds each found more of one defect than the round before -- a git command, a
# file read or a directory listing whose status was discarded, and whose failure
# was then read as "nothing there", "empty" or "end of input", every one of which
# CONFORMS:
#
#   `nul=$?` inside `{ ...; nul=$?; }` makes the GROUP succeed, so the `||` that
#   was meant to catch a failed open never ran and every non-zero read status
#   became end-of-file: `/proc/self/mem` as a listing was exit 0 `conforms`.
#
#   A process substitution's status is not the command's, so `done < <(git
#   ls-files …)` followed by `return 0` read an unreadable `.git/index` as "git
#   records nothing at this path", and the filesystem then decided.
#
#   Testing that `.git/.` is accessible says nothing about the metadata inside
#   it, so `chmod 000 .git/HEAD` made both discovery probes exit 128, "no
#   repository" was inferred, and the fallback conformed with empty stderr.
#
#   A private copy that went UNREADABLE between the command that wrote it and the
#   read that parsed it. `cat` had copied a listing at exit 0; `read … < copy`
#   then failed to open, reported the same 1 it reports at end of input, and the
#   helper returned SUCCESS WITH EMPTY BYTES. Owning the file establishes nothing
#   about reading it.
#
#   And -- last round, IN THE HELPERS WRITTEN TO END THIS, three of them at once
#   and each at a different sub-step. The REDIRECTION that opens a capture's
#   destination reports its failure to nobody inside the group, so a copy that
#   would not open left the status at 0 and the PREVIOUS capture's bytes, sentinel
#   and all, to be parsed as this one's. `list_dir` took its names from a GLOB
#   after a separate `ls` had exited 0, so a directory made unreadable in between
#   was an empty one. And `repository_above` never looked at the NUL flag
#   read_file set for it, lost a `.git` file's gitdir pointer, and put the listing
#   back on the filesystem.
#
#   And the round after that, IN `capture`: A STEP THAT RAN AND WAS NEVER ASKED
#   HOW IT WENT. It writes a sentinel byte to each copy so a truncated capture
#   can be told from a whole one, AND CHECKED NEITHER WRITE. On a listing whose own last
#   byte is `0x01`, failing only the STDOUT sentinel -- the real builtin `printf`
#   exiting 1, `Bad file descriptor` -- left the INPUT'S trailing byte to be
#   mistaken for the marker the helper never wrote and stripped as if it were
#   that marker. A filename that was never filed appeared and MATCHED: exit 0
#   `conforms` with empty stderr, where the same listing refuses at exit 1 with
#   the write intact. A failed write there does not merely lose bytes; it
#   MANUFACTURES a finding. The marker's own status is now checked before
#   anything is read back through it.
#
#   And the round after that, IN `list_dir`: A VALUE HANDED TO A TOOL WITH AN
#   ARGUMENT GRAMMAR OF ITS OWN. A RELATIVE starting path went straight to
#   `find`, whose operands are a starting-point list followed by an EXPRESSION
#   and which tells the two apart by SPELLING. Measured on findutils 4.9.0, each
#   on a directory a caller named: `find ! -mindepth 1 -maxdepth 1 -print0` is
#   exit 0 AND NO OUTPUT, so
#   an empty enumeration read as "this directory names no finding" and an
#   ambiguous name that the SAME listing refuses at exit 1 by its absolute
#   spelling conformed at exit 0; `find ( -mindepth 1 …` is exit 1, `invalid
#   expression`, a false red on a real listing; and `find -H -mindepth 1 …` is
#   exit 0 having enumerated the CURRENT directory, because `-H` is an option and
#   the starting-point list was then empty. `--` saves none of them -- find's
#   expression grammar begins before the operand list and no separator moves it,
#   and `find -- ! -mindepth 1 -maxdepth 1 -print0` is exit 0 with no output too.
#   So the rule is by CONSTRUCTION and not a list of hostile spellings: that list
#   belongs to the implementation and not to us, and `)` and `,` are tokens of the
#   same grammar that findutils 4.9.0 happens to accept as paths in leading
#   position. An absolute path begins with `/`, which starts no token of it, so
#   only a relative one is prefixed.
#
#   AND THE ROUND AFTER THAT, IN THE SAME `case`: A PREFIX IS A REWRITE, AND A
#   REWRITE HAS TO ASK WHICH INPUTS IT IS REWRITING THAT IT DID NOT MEAN TO. `./`
#   is a valid thing to prepend only to a path that is ACTUALLY RELATIVE, and the
#   arm that prefixed everything failing `/*` prefixed a native Windows absolute
#   path too: `C:/…` begins with a drive designator and not a separator, so
#   `./C:/…` is no path at all. Measured in Git Bash on Windows Server 2025 --
#   bash 5.2.37, git 2.50.1.windows.1, GNU findutils 4.10.0 -- on a directory
#   inside a real `.git`, which is one of the shapes where discovery answers
#   `false` and the filesystem is the whole of the evidence: `find C:/…
#   -mindepth 1 -maxdepth 1 -print0` is exit 0 and enumerates both names, and
#   `find ./C:/… …` is exit 1 `No such file or directory`. Whole-validator, same
#   listing, four spellings: `C:/…` and `C:\…` were REFUSED as "a directory whose
#   entries could not be listed" while `/c/…` and the relative name answered exit
#   1 `names 2 findings`. So the arm is the set of spellings that are already
#   ANCHORED -- a leading `/`, and a drive designator -- which is closed PER
#   PLATFORM where find's token set is open PER IMPLEMENTATION. Leaving a drive
#   designator unprefixed is safe on POSIX too, where `C:/x` is an ordinary
#   relative path: the prefix exists only to stop find reading a path as an
#   expression, and no token of that grammar begins with a letter. That also
#   means POSIX CANNOT WITNESS THIS HALF -- `./C:/x` names the same directory
#   there -- so the fixture asserts only that the unprefixed spelling still
#   answers alike written relative and written absolute, and the Windows run is
#   the witness.
#
#   AND THE ROUND AFTER THAT: THE ANCHORED SET WAS NAMED FROM ONE SPELLING AND
#   NOT FROM THE CLASS. `C:/…` was added and `\\server\share\…` and the
#   drive-relative `\Windows\…` were left in the prefixed arm, so the repair
#   closed the spelling it was shown and not the set the sentence above claims to
#   describe. A BACKSLASH now anchors too, which is both of those at once, and the
#   three arms are every spelling Windows roots a path with: `/…` and `/c/…`,
#   `C:\…` and `C:/…`, `\\server\share\…` and `\Windows\…`. Safe on POSIX by
#   the same argument as the drive designator -- no token of find's grammar begins
#   with a backslash either, and a POSIX directory named `\Windows` enumerates
#   from its bare relative spelling: measured on findutils 4.9.0, exit 0 naming
#   `\Windows/inside`.
#
#   ABSOLUTISING THE STARTING PATH INSTEAD WOULD NOT CLOSE THIS CLASS, and it was
#   asked. The bang finding offered it and its evidence is right that an absolute
#   path cannot parse as an expression -- but `${PWD%/}/$dir` has to decide WHICH
#   paths are relative for exactly the same reason `./$dir` does, and its failure
#   on the ones it gets wrong is identical: `/c/repo/C:/x` names nothing where
#   `./C:/x` names nothing. It would move this decision from one that needs no
#   platform test to one that does, because "is already anchored" is closed per
#   platform while "no find token begins with this" is closed per grammar. The
#   one construction that needs no classification at all -- appending `/.`, so the
#   string can be no exact token -- does not close it either: measured on the same
#   findutils, `-name/.` is exit 1 `unknown predicate`, and a SYMLINK to a
#   directory goes from enumerating nothing to enumerating its target, which is a
#   different answer and not a repair.
#
#   AND THE ROUND AFTER THAT: THE SAME DEFECT WAS LIVE ON A THIRD ARM, AND THE
#   ANSWER IS NOT A THIRD ARM. Three rounds had each taught ONE walk ONE more
#   spelling -- the drive root, then the anchored set -- while FOUR separate
#   `${x%/*}` strips decided what "one component shorter" meant, and the ascent's
#   was still forward-slash only: `C:\repo\findings` and `\\server\share\findings`
#   strip to themselves there, the walk reads "did not shorten" as "is a top", and
#   THE ASCENT NEVER RUNS. That is the same false green the forward-slash spelling
#   had a round earlier, on the arm nobody had been shown yet, and a fourth
#   spelling would have been a fourth round. `path_parent` is now the only place
#   that decides it and all four walks go through it; its header states the rule,
#   the roots, the UNC share and why a POSIX path keeps its own separator set.
#
#   THE THREE SITES THAT SHARE THE VOCABULARY ASK THREE DIFFERENT QUESTIONS, and
#   that is why their bodies differ and should. `list_dir` asks whether a spelling
#   is ALREADY ANCHORED so that a `./` prefix would break it -- closed PER GRAMMAR,
#   the same answer for all three arms, so its body does nothing for all three.
#   `locate_listing` asks whether a spelling HAS A TOP OF ITS OWN -- closed PER
#   PLATFORM, so `/` is anchored everywhere while `\…` and `C:…` are anchored only
#   where they name what they name, which is the `-ef` test and is why those two
#   arms are together and `/` is apart. `path_parent` asks WHICH BYTES DIVIDE THE
#   COMPONENTS, and answers it from the same three arms. One vocabulary, three
#   questions, each stated -- rather than three bodies that differ because of
#   which round met which spelling.
#
#   TWO OTHER SITES READ A NATIVE WINDOWS ABSOLUTE PATH AS A RELATIVE ONE, AND ONE
#   OF THEM IS NOW REPAIRED. `repository_above` joined `${PWD%/}/$dir` onto
#   anything not beginning with `/` so its walk had a top to stop at; the ascent
#   then made GIT hand it a native parent, and the false red stopped needing a
#   native spelling from the caller to reach it at all. The join has moved to
#   `locate_listing`, which roots the caller's anchor once -- AGAINST A SET THAT IS
#   NOT THIS ONE, and reading this one's answer as that one's was a false green:
#   "can this spelling parse as a find expression" is closed PER GRAMMAR, "does
#   this spelling have a top of its own" is closed PER PLATFORM, and the second
#   question with the first's three arms left every POSIX listing spelled `C:/…`
#   or `\…` unrooted. See that function's own paragraphs. The walk there has a
#   root test that is not `/`. Measured on the same guest: a clean standalone repository, one
#   committed finding at its root, spelled `.`, exit 1 `git could not say whether
#   'C:/Users/…' is inside a work tree` before and exit 0 `conforms` after; and a
#   LOOSE directory holding two findings, in no repository at all, exit 1 `git
#   could not say what it records for 'C:/…'` before and exit 1 `names 2 findings`
#   -- the real verdict -- after, for `C:/…`, `C:\…` and `\\localhost\C$\…` alike.
#
#   THE SITE THAT IS NOT REPAIRED is `locate_listing`'s COMPONENT CHAIN, built from
#   `${PWD}/$path` so it holds the components the caller named plus the ones the
#   shell is standing in. Rooting that chain natively is not the same one-line
#   decision: its prefix arithmetic is `/`-rooted throughout and a drive root would
#   need a terminator in the chain walk as well as in this test, and skipping the
#   join for a drive designator would truncate a POSIX chain over a directory
#   legitimately named `C:`. Measured on the same guest it is a FALSE RED and not a
#   false green: a repository's own root spelled `C:/…` refuses as "no part of the
#   path as it was written names that root", where `/c/…` and `.` both answer.
#
#   WHAT THAT CHAIN DID TAKE is the join itself: `$PWD` reaches it and the anchor
#   with its trailing separator removed, because run from `/` the join spells
#   `//findings` and a LEADING RUN OF TWO SEPARATORS is how a UNC path is written.
#   `path_parent` stops at a share root, so a manufactured one would make
#   `//a/b` a top and hide a repository at `/a`. The chain matches by INODE and
#   cannot care which spelling it holds; the anchor walks, and does.
#
#   AND `normalise_listing_path` IS `/`-ONLY ON PURPOSE, which is the other place
#   a separator is read. It canonicalises THE CALLER'S OWN TEXT -- a listing
#   spelled `findings/.` is the directory `findings` -- where the walks work on a
#   path that has been ROOTED and whose separator set the rooting decides. A
#   backslash is a legal byte in a POSIX filename, so splitting the caller's text
#   on one would break a directory legitimately named `a\b`. The cost is that a
#   NATIVE spelling with a trailing backslash arrives uncanonicalised, and
#   `path_parent` takes it off rather than reading the empty last component as a
#   root: one directory, one verdict, which is the property that rule exists for.
#
# Three helpers were not a chokepoint while each had its own way to bytes, so
# there is ONE CAPTURE PRIMITIVE and they are its callers. `git_probe` is the
# only place this file runs git, `read_file` the only place it opens a file for
# reading, `list_dir` the only place it enumerates a directory -- and `capture`
# is the only place any of the three obtains a byte.
# .github/scripts/test-pr-policy.sh LINTS everything below the AUDITED HELPERS
# END marker for a command that is not a shell builtin or a function defined in
# this file, a call to `capture` or anything else the region keeps to itself, a
# redirection from a path, and a backtick. It is a best-effort text scan and not
# a proof: it is aimed at mistakes made in good faith, it has been walked past
# by constructs nobody had listed, and the misses found so far are listed and
# tested there. The guarantee is the audited region: a stated number of lines,
# capped in that gate and few enough to read whole, and every edit to it is an
# edit under .github/scripts/, which the first limb of MAINTAINING.md step 7
# leaves with the owner. The rest of the file is read as any diff is read, with
# the lint beside the reading and not in place of it.
#
# `git_probe`'s contract is the part that matters: the caller ENUMERATES the exit
# statuses it is prepared to read as answers, and any other status refuses the
# whole run. "There is no repository here" is an answer at a call site that says
# so; 128 from metadata git could not read never is, and the two are the same
# status. Distinguishing them is the caller's job and this makes the caller do
# it, because a helper that returned "no records" for both is the defect above.
#
# `read_file`'s contract is the other half: the caller's path is OPENED ONCE, by
# this shell, and copied to a private file whose read status is taken from the
# copying command rather than from a builtin that reports end-of-input and a
# read error with the same 1. Nothing parses the caller's path a second time --
# a path is not a value and can hold different bytes at every open -- and the
# copy is in a directory this script made, so no rename can land between the
# check and the parse. THAT THE COPY ITSELF WAS READ IS CHECKED and not assumed:
# every private file ends with a sentinel byte, and a read that does not reach it
# is a failure whoever owns the file. AND ITS WHOLE ANSWER IS A STATUS: 0, 1, 2
# and 3, where 3 is a NUL in the bytes. That was a flag until a caller ignored
# it, and a flag a caller may ignore is not a contract.
#
# A PATH IS NORMALISED BEFORE IT IS JUDGED. `findings`,
# `findings/`, `findings/.`, `<repo>//findings` and
# `<repo>/./findings` are one listing, and they answered differently: appending
# `/.` moved the question from `findings` to `.`, and a committed symlink at
# `findings` that the plain spelling refused at exit 1 conformed at exit
# 0 with three characters added. The spelling is reduced to components first,
# and the path the ledger is asked about is built from THOSE components -- never
# from where the filesystem takes them, which is the whole of why an ancestor
# that is a link can no longer change the answer.
set -euo pipefail
export PATH="/usr/bin:/bin:$PATH"

# The entries of a DIRECTORY with no repository over it are read with a GLOB,
# because a newline is legal in a filename and `ls` writes one name per line.
# These two settings are what keep that glob honest, and it is the only one in
# this file: a pattern that matches nothing has to be an empty list rather than
# the pattern itself -- `dir/*` standing for itself is a name that is not there
# -- and a GLOBIGNORE that matches drops names from the expansion in silence,
# which is the narrowing every rule below refuses.
#
# Measured on bash 5.2.21 rather than assumed, because the obvious sentence is
# wrong: a GLOBIGNORE INHERITED from the environment is INERT, and stays inert
# until something assigns it -- `GLOBIGNORE="$GLOBIGNORE"` is enough to wake it,
# and then `dir/*` loses every name the pattern matches. The value is inherited
# whether or not it is honoured, so it is unset here rather than left lying
# where an assignment could wake it. `unset` leaves the glob complete; that was
# executed too.
shopt -s nullglob
unset GLOBIGNORE

# AND THE PATHSPEC-MAGIC VARIABLES ARE UNSET, because they change WHICH PATHS git
# matches for the pathspecs THIS FILE constructs, and that moves a verdict. Every
# `ls-files` below names its path as `:(literal)<path>`, so that a listing at
# `:weird` is a name and not pathspec magic; `GIT_LITERAL_PATHSPECS=1` turns that
# whole prefix INTO the literal name `:(literal)<path>`, which matches nothing, so
# the ascent that reads a superproject's `160000 findings` saw no record, did not
# refuse, and answered a submodule's own index -- the initialised-submodule ledger
# switch reached through the environment. Measured at git 2.43.0: with it exported,
# a clean superproject recording `findings` at a gitlink conformed at exit 0 where
# the clean run refuses; `GIT_GLOB_PATHSPECS`, `GIT_NOGLOB_PATHSPECS` and
# `GIT_ICASE_PATHSPECS` are compatible with an explicit `:(literal)` and moved no
# verdict, but they narrow or widen a match all the same and are unset with it. None
# of them names a repository, so none is put back for any probe -- not even for the
# asks below that put back the three names that do -- and it is why `GIT_CONFIG_*` and
# the trace variables, which do NOT change which paths a pathspec names, are still left
# alone (a trace descriptor that collided with a capture copy is handled where the copy
# is opened, not here).
unset GIT_LITERAL_PATHSPECS GIT_GLOB_PATHSPECS GIT_NOGLOB_PATHSPECS GIT_ICASE_PATHSPECS

# AND WHICH REPOSITORY A CALLER'S ENVIRONMENT NAMES IS GIT'S TO SAY. THIS FILE ASKS
# GIT AND NEVER WORKS IT OUT. `GIT_DIR`, `GIT_WORK_TREE` and `GIT_INDEX_FILE` are how
# a caller tells git which git directory, work tree and index a directory belongs to,
# and git is the only thing that defines what a spelling of them means: relative to
# which directory, what `.` and a trailing `/.` name, what a git directory with no work
# tree takes as its root, what an index path is relative to. Rounds 10 to 12 read those
# values here, and each round's review met a spelling the reading got wrong -- a
# `GIT_WORK_TREE=.` whose prefix was stripped by spelling, so a materialised 120000
# conformed and a sparse finding refused; a relative `GIT_DIR` that named nothing at
# the caller's directory, re-anchored by `-C` onto metadata planted inside the listing;
# a fallback that never asked the recorded ancestors, so a file listing below a
# `160000` was read; and a superproject reachable ONLY through the names, hidden with
# them, and its `160000` with it. Each was exit 1 at `231c1aad` and exit 0 `conforms`
# at `9980591a`, and each was a site where this file answered git's question for it.
#
# SO A LISTING CAN BE IN TWO REPOSITORIES, AND GIT IS ASKED ABOUT EACH.
#
#   THE ONE ITS PATH REACHES is git's discovery from the listing, and every walk below
#   asks it with the three names CLEARED -- here, once, above every probe -- because a
#   name left exported makes every step of a walk answer about the name rather than
#   about the path. Measured while the walks still ran with the names exported, one at
#   a time against the clean control: `GIT_WORK_TREE` made the ascent's question about a
#   PARENT directory answer about the pin, and a clean standalone repository spelled
#   `.` refused; `GIT_DIR` or `GIT_INDEX_FILE` pointed at a gitlinked repository's own
#   metadata made every probe answer out of that repository, and the gitlink conformed.
#
#   THE ONE THE ENVIRONMENT NAMES is asked of git ONCE, from the caller's own directory,
#   with the names put back exactly as exported, empty ones included: `rev-parse
#   --absolute-git-dir`, `--show-toplevel` and `--path-format=absolute --git-path
#   index`. What comes back is three absolute paths GIT printed, and every later read of
#   that repository's records exports those three and nothing the caller spelled, so no
#   `-C` can re-anchor anything. `resolve_deployment` asks; `ledger_probe` reads.
#
# AND A LISTING IS JUDGED IN THE REPOSITORY THE ENVIRONMENT NAMES, OR NOT AT ALL.
# `judge_in_deployment` is the whole of the rule and it has four arms:
#
#   1. Git could not resolve that repository -- a git directory that is not one, a name
#      exported empty, a work tree it will not take. REFUSED: a repository nothing can
#      be asked about is not one a listing conforms in.
#   2. The listing is not inside its work tree. REFUSED, save one input: a regular file
#      in no repository at all is a list of names somebody wrote -- the workflow builds
#      three -- and not a ledger, so it is read exactly as it is read with nothing
#      exported. Not where `GIT_DIR` is exported without `GIT_WORK_TREE`: that work
#      tree is rooted wherever git is asked from, so "outside" says where the CALLER
#      stands, and a materialised 120000 outside the caller's directory is a regular
#      file whose target text would be read as names. A listing is inside the work
#      tree where a component the caller WROTE is that root, matched by inode, and the
#      rest of what they wrote does not climb back out of it through a `..` -- the
#      test `name_listing` makes, and the one git makes of a pathspec: measured at git
#      2.43.0, a path written through a link TO the work tree's root is inside it, and
#      one written through a link to a directory BELOW the root is `outside repository`.
#   3. The path reaches a repository of its own as well. Both are asked what they record
#      at the listing, and anything but the same answer is REFUSED. One directory with
#      two ledgers is settled by neither: this is where a hidden superproject's `160000`
#      refuses over the submodule's own index -- and, nested the other way round, where a
#      submodule's own index the names select refuses under its superproject's `160000`
#      -- and a foreign `GIT_INDEX_FILE` over a repository refuses rather than answers.
#   4. The path reaches no repository. The named repository's records DECIDE, read by
#      `recorded_kind_of` exactly as any records are -- recorded type before checkout
#      shape, ancestors included -- where the environment names BOTH its git directory
#      and its work tree, which is how `git --git-dir=… --work-tree=…` is spelled. A git
#      directory alone makes whatever directory git is asked from the work tree's root,
#      which says where the ASKER stands and places no listing; a work tree or an index
#      alone takes its repository from discovery at the caller's directory, which is not
#      the listing's. Either is refused.
#
# AND THE REPOSITORY THE ENVIRONMENT NAMES IS THE ONE THAT IS READ, WHICH IS THE HALF THE
# FOUR ARMS DID NOT SAY. They settle which repository JUDGES a listing; which one is READ
# to judge it was left to `name_listing`, whose ascent -- discovery's way from a work
# tree's own root out to the repository above that records it -- was taken for the named
# repository too, and cleared `ledger_is_deployment` as it went. So arm 3 compared the
# repository above with ITSELF. `outer` committing finding A under `findings/`, the names
# selecting `outer/findings` through a second index recording A and a twin B, and `.`
# asked from `outer/findings`: exit 0 `conforms` at `e3a91ff3`, an untruncated `strace`
# counting three opens of `outer/.git/index` and none of the selected one, where
# `231c1aad` refuses `names 2 findings`; a selected index recording no finding, or nothing
# at all, conformed alike. It entered with `62bc799b`, which cleared the names for every
# probe -- `4bcf49f3` exit 1, `62bc799b` exit 0, on all three -- and each round since
# closed another face of that one move. So the named repository's root is never ascended
# from, and no ascent ever stands in for the selected ledger. A repository above it is
# the PATH's, which `locate_listing` reaches by that same ascent, and where it records the
# listing otherwise than the selected one does, that is arm 3's refusal -- whichever of the
# two is nested in the other.
#
# SO WHAT EXPORTING THE NAMES CAN CHANGE IS STATED HERE RATHER THAN LEFT TO BE FOUND.
# Where the path reaches a repository, the run with them exported gives exactly the
# answer the run without them gives, or it refuses. Where the path reaches none, the
# named repository's records answer in place of the names the filesystem holds, or it
# refuses -- save a regular file or a link outside the named work tree, which is read
# as it always is wherever that work tree is not simply the caller's own directory.
#
# WHAT THIS DOES NOT ENFORCE, MEASURED RATHER THAN ASSUMED, because "cannot move
# a verdict" stood here as an assertion and two reviews then argued it both ways.
# `GIT_CONFIG_*` and the trace variables change how git talks rather than which
# repository it talks about, and are left alone. What was RUN, at git 2.43.0:
# injecting `core.bare=true` through `GIT_CONFIG_COUNT`/`_KEY_n`/`_VALUE_n`
# leaves `--is-inside-work-tree` `true` and `--is-bare-repository` `false`, with
# `git config --get core.bare` answering `true` as the control that the injection
# reaches git at all -- git honours the value as CONFIG and still decides
# bare-ness from the DISCOVERED LAYOUT. That is one key at one version and not a
# property of the namespace. `GIT_CEILING_DIRECTORIES` DOES move a verdict and is
# deliberately not enforced: with the repository's own root as a ceiling, a
# listing that conforms at exit 0 refuses at exit 1 `git could not say what it
# records`, `GIT_CEILING_DIRECTORIES` naming a path that is not there conforms as
# the control, and `231c1aad` refuses identically -- a REFUSAL WITH A NAMED
# REASON, which is the direction this file wants, and not this pull request's
# regression. The rule above is about the three names, and is not widened to a
# fourth. `GIT_DISCOVERY_ACROSS_FILESYSTEM=0` did not move the verdict in the
# fixture that was run, and that fixture crosses no filesystem boundary: UNTESTED,
# not cleared. Nor did `GIT_COMMON_DIR` naming a BARE repository's directory, which
# is where a discovered repository's config would be read from: over an ordinary
# repository whose index records two findings of one description and whose checkout
# holds one, `--is-inside-work-tree` stayed `true` and the run refused `names 2
# findings` at `231c1aad`, at `9980591a` and here alike -- one shape at git 2.43.0,
# and not a property of the variable.
#
# THE NAMES ARE RECORDED BEFORE THEY ARE CLEARED, because the refusal has to say
# which of them was there, and SET BUT EMPTY IS ONE OF THEM: at git 2.43.0 an
# empty `GIT_DIR` is `fatal: not a git repository: ''`, an empty `GIT_WORK_TREE`
# is `fatal: The empty string is not a valid path`, and an empty `GIT_INDEX_FILE`
# makes `git ls-files` print nothing and exit 0 -- an empty ledger, which is the
# substitution this gate is about. This is one process's environment and nothing
# the caller's own git commands see.
#
# THE VALUES ARE RECORDED WITH THEM, for the one ask `resolve_deployment` makes
# and for nothing else: nothing in this file reads them, it hands them back to git.
# They are held in variables this file writes and never in the environment, so
# outside that ask and `ledger_probe` there is no exported name for a probe to find.
environment_ledger=''
environment_git_dir=''
environment_work_tree=''
environment_index_file=''
environment_git_dir_named=0
environment_work_tree_named=0
environment_index_file_named=0
if [[ -n "${GIT_DIR+set}" ]]; then
  environment_ledger="$environment_ledger GIT_DIR"
  environment_git_dir="$GIT_DIR"
  environment_git_dir_named=1
fi
if [[ -n "${GIT_WORK_TREE+set}" ]]; then
  environment_ledger="$environment_ledger GIT_WORK_TREE"
  environment_work_tree="$GIT_WORK_TREE"
  environment_work_tree_named=1
fi
if [[ -n "${GIT_INDEX_FILE+set}" ]]; then
  environment_ledger="$environment_ledger GIT_INDEX_FILE"
  environment_index_file="$GIT_INDEX_FILE"
  environment_index_file_named=1
fi
environment_ledger="${environment_ledger# }"
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE

branch="${1:-}"
merge_base_findings="${2:-}"
head_findings="${3:-}"
range_findings="${4:-}"
# The two diff listings. They are always FILES a caller built, never a directory to enumerate, so
# they are not put through normalise_listing_path -- which exists because `findings` and
# `findings/.` are one DIRECTORY and answered differently, a question a file does not raise.
changed_paths="${5:-}"
added_findings="${6:-}"

slug_re='[a-z0-9]+(-[a-z0-9]+)*'
# The eight categories, shared across four files: .github/scripts/validate-pr-body.sh's category
# case, scripts/lane.sh's effort_for / is_non_security_category, scripts/pr-review-parse.py's
# CATEGORIES, and this pattern. All four move together; each of them says so.
category_re='(correctness|crash-consistency|security-trust|portability|liveness|performance|compatibility|docs-contract)'

# The vocabulary is held in a variable rather than written by `cat`, which is an
# external command; `read` and `printf` are builtins. `read -d ''` stops at end
# of input and reports it with 1, which is the whole heredoc and not a failure.
vocabulary_text=''
IFS= read -r -d '' vocabulary_text <<'VOCABULARY' || true

The head branch must be one of:

  feature/<slug>                  new behaviour
  refactor/<slug>                 behaviour-preserving change
  docs/<slug>                     documentation only
  standards/<slug>                a standards/ section, or a sweep under one
  ci/<slug>                       gates, workflows, scripts/ and .github/
  gate/<slug>                     a cumulative review-gate report
  findings/<slug>                 findings/ alone: filing or curating
  fix-P<n>/<category>_<desc>      exactly one finding, n in 0..3
  bulk-fix-P<n>/<slug>            a batch of findings, n in 2..3

<slug> and <desc> are lower-case words joined by single hyphens, e.g.
`feature/pr9-repair-execution`. <category> is one of correctness,
crash-consistency, security-trust, portability, liveness, performance,
compatibility, docs-contract, and a fix-P*/ branch names one finding:

  findings/P1_correctness_202609040301_pid-identity-under-a-host-wildcard-waiter.md
  fix-P1/correctness_pid-identity-under-a-host-wildcard-waiter

That finding is looked for anywhere in this pull request, not just at its two
ends: the merge-base tree, the head tree, and every commit between them. A
repair that deleted the file is resolved by the merge base; a pull request that
files the finding and repairs it in one go is resolved by its own commits,
whichever one the file lived in. Only a regular file git RECORDS is a finding: a
directory or a symlink carrying a finding's name is not one, and neither is a
file the checkout holds and the index does not.

There is no fix/<slug> prefix. A bug worth a branch is worth a finding, so file
the finding and branch fix-P<n>/ after it. findings/<slug> is for a pull request
that touches findings/ and nothing else; it is not somewhere to put a
repair. That limit is checked against the pull request's own diff, not taken on
trust: a findings/ branch changing a path outside findings/ is refused,
and the paths are named. It is what makes that prefix's cheap review safe.

A file this pull request ADDS OR RENAMES under findings/ is a finding:
its name starts P0_, P1_, P2_ or P3_, and its frontmatter severity: is one of
P0, P1, P2 and P3. Files the diff leaves alone are not checked, so a name
already on master never turns another pull request red. findings/README.md
and findings/PROCESS.md, the directory's own documents, are the one exemption,
by exact path.

There is deliberately no prefix for a `test`, `chore`, `perf`, `security` or
`build` change even though those are valid title types. If you need one, that is
a gap in the vocabulary to raise rather than a name to work around: say so and
the rule changes in MAINTAINING.md.
VOCABULARY

vocabulary() {
  printf '%s' "$vocabulary_text" >&2
}

# Two spaces in front of every line of a captured message, so a refusal can
# QUOTE what git said without any decision being taken from it. A `while read`
# loop and not `sed`, which is an external command.
indent() {
  local line
  while IFS= read -r line; do
    printf '  %s\n' "$line" >&2
  done <<< "$1"
}

fail() {
  echo "branch-name-policy: $*" >&2
  vocabulary
  exit 1
}

[[ -n "$branch" ]] || fail 'no branch name was given'

# ==== AUDITED HELPERS BEGIN ===================================================
#
# The only place this file may run a command, open a file for reading or
# enumerate a directory -- and, because three rounds of repairs each left one
# helper a private route to its bytes, THE ONLY PLACE ANY BYTES MAY BE CAPTURED.
# `capture` is that primitive; `git_probe`, `read_file` and `list_dir` are its
# only callers and have no other route to bytes at all. The block above is the
# history each contract was written out of; this region is the code. The rest
# of the file is read as any diff is read, with the lint of it in
# .github/scripts/test-pr-policy.sh beside the reading and not in place of it.
# This region is capped in that gate and few enough lines to read whole, and
# every edit to it is an edit under .github/scripts/, which the first limb of
# MAINTAINING.md step 7 leaves with the owner.

# Where a private copy goes: this script's own directory, mode 700 from mktemp,
# so a copy taken here cannot be replaced between the check and the parse --
# which is the defect a caller's path carries and a private file does not.
probe_dir=''
remove_probe_dir() {
  [[ -z "$probe_dir" ]] || rm -rf -- "$probe_dir"
}
trap remove_probe_dir EXIT
probe_dir="$(mktemp -d "${TMPDIR:-/tmp}/branch-name-policy.XXXXXX")" || {
  echo "branch-name-policy: no writable temporary directory, so no command's" >&2
  echo "  output can be captured with its status. Refusing rather than deciding" >&2
  echo "  '$branch' from probes whose failures cannot be separated from their" >&2
  echo "  answers." >&2
  exit 1
}

# read_private <path>: the sentinel-terminated private copy at <path>, as
# `private_records` -- its NUL-delimited records -- and `private_tail`, what
# followed the last NUL with the sentinel taken off. 1 unless the bytes were read
# all the way to that sentinel. The open is `exec`, whose status is a status;
# `read` alone reports end of input and a read error with the same 1.
private_records=()
private_tail=''
read_private() {
  local path="$1" record
  private_records=()
  private_tail=''
  { exec 8< "$path"; } 2>/dev/null || return 1
  record=''
  while IFS= read -r -d '' record <&8; do
    private_records[${#private_records[@]}]="$record"
    record=''
  done
  exec 8<&-
  [[ "$record" == *$'\001' ]] || return 1
  private_tail="${record%$'\001'}"
  return 0
}

# capture <stdout-copy> <stderr-copy> <stdin> -- <command>...: run one command
# and hand its bytes back, or refuse. <stdin> is `fd9` for the one producer that
# must read the descriptor read_file has already opened, and `none` for a
# producer that must read nothing. It returns 0 only if ALL FOUR of these held,
# and a helper that checked three of them was a P1 in each of the last three
# rounds:
#
#   1. THE DESTINATION OPENED. A redirection on a command group reports its
#      failure to nobody inside the group, so `{ cmd || rc=$?; } > copy` over an
#      unwritable copy leaves `rc` at 0 -- and the PREVIOUS capture's bytes in
#      the file, sentinel and all. The open here is `exec`, whose status is a
#      status, and it truncates, so a destination that opens holds nothing from
#      before.
#   2. The producer ran WITH FDS 3 AND 4 CLOSED, so `GIT_TRACE=3` could not write git's
#      trace into a copy and be parsed as its output, and ITS status is `capture_status`.
#   3. BOTH SENTINELS WERE WRITTEN. The marker is this primitive's OWN write, its
#      status was the one nobody read, and the cost was a finding nobody filed.
#   4. Both copies read back as far as their sentinel.
#   5. Nothing is handed back unless 1 to 4 held. `capture_records` and
#      `capture_tail` are the producer's stdout; `capture_err` is its stderr past
#      the last NUL, which for the text git writes is all of it, and is QUOTED in
#      a refusal and never parsed; `capture_error` says which of the five failed.
capture_status=0
capture_records=()
capture_tail=''
capture_err=''
capture_error=''
capture() {
  local out="$1" err="$2" stdin="$3" marked_out=0 marked_err=0
  shift 3
  [[ "${1:-}" == -- ]] || {
    echo "branch-name-policy: internal error: capture was called without --" >&2
    exit 1
  }
  shift
  capture_status=0
  capture_records=()
  capture_tail=''
  capture_err=''
  capture_error=''
  { exec 3> "$out"; } 2>/dev/null \
    || { capture_error="its output could not be captured: '$out' would not open"; return 1; }
  { exec 4> "$err"; } 2>/dev/null \
    || { exec 3>&-; capture_error="its errors could not be captured: '$err' would not open"; return 1; }
  if [[ "$stdin" == fd9 ]]; then
    { "$@" 3>&- 4>&- || capture_status=$?; printf '\001' || marked_out=$?; printf '\001' >&2 || marked_err=$?; } >&3 2>&4 <&9
  else
    { "$@" 3>&- 4>&- || capture_status=$?; printf '\001' || marked_out=$?; printf '\001' >&2 || marked_err=$?; } >&3 2>&4 </dev/null
  fi
  exec 3>&- 4>&-
  (( marked_out == 0 && marked_err == 0 )) \
    || { capture_error='the marker that says it was captured whole could not be written'; return 1; }
  read_private "$err" \
    || { capture_error='what it printed could not be read back'; return 1; }
  capture_err="${private_tail%$'\n'}"
  read_private "$out" \
    || { capture_error='its output could not be read back to the end'; return 1; }
  if (( ${#private_records[@]} > 0 )); then
    capture_records=( "${private_records[@]}" )
  fi
  capture_tail="$private_tail"
  return 0
}

# git_probe <expected-statuses> -- <git arguments>...
#
# <expected-statuses> is a comma-separated list of the exit statuses THIS CALLER
# READS AS ANSWERS. Any other status refuses the whole run: a status nobody
# enumerated is not an absence, an empty set or an end of input, and reading it
# as one of those is every wrong acceptance this gate has given. `probe_status`
# is git's own status; `probe_records` its stdout split on NUL, the one byte no
# pathname holds; `probe_text` the first record without its line ending, for the
# probes that answer in one word; `probe_stderr` what git said, kept so a refusal
# can QUOTE it without any decision being taken from it.
probe_status=0
probe_text=''
probe_stderr=''
probe_records=()
git_probe() {
  local expected="$1"
  shift
  [[ "${1:-}" == -- ]] || {
    echo "branch-name-policy: internal error: git_probe was called without --" >&2
    exit 1
  }
  shift
  probe_status=0
  probe_text=''
  probe_stderr=''
  probe_records=()
  command -v git >/dev/null 2>&1 || {
    echo "branch-name-policy: git is not on PATH, so what it records for a listing" >&2
    echo "  cannot be read at all. That is refused rather than judged by the" >&2
    echo "  filesystem, which cannot see a recorded mode. '$branch' was not judged." >&2
    exit 1
  }
  capture "$probe_dir/git.out" "$probe_dir/git.err" none -- git "$@" || {
    echo "branch-name-policy: git ran and $capture_error, so what it records is not" >&2
    echo "  known. That is refused rather than read as a repository that records" >&2
    echo "  nothing. '$branch' was not judged." >&2
    exit 1
  }
  probe_status="$capture_status"
  probe_stderr="$capture_err"
  if (( ${#capture_records[@]} > 0 )); then
    probe_records=( "${capture_records[@]}" )
  fi
  # Output that did not end in a NUL: `rev-parse` answers in one line, and no
  # probe here may lose it.
  if [[ -n "$capture_tail" ]]; then
    probe_records[${#probe_records[@]}]="$capture_tail"
  fi
  if (( ${#probe_records[@]} > 0 )); then
    probe_text="${probe_records[0]}"
    probe_text="${probe_text%$'\n'}"
  fi
  case ",$expected," in
    *",$probe_status,"*) return 0 ;;
  esac
  echo "branch-name-policy: git exited $probe_status, which this call does not read" >&2
  echo "  as an answer. It reads $expected and nothing else." >&2
  echo "    git $*" >&2
  echo "  A status nobody enumerated is refused rather than read as 'nothing" >&2
  echo "  recorded': that reading is what let an unreadable index, an unreadable" >&2
  echo "  config and an unreadable HEAD each conform. '$branch' was not judged." >&2
  if [[ -n "$probe_stderr" ]]; then
    indent "$probe_stderr"
  fi
  exit 1
}

# read_file <path>, whose whole answer is its STATUS: 0 the file was read and
# `file_bytes` holds all of it; 1 it could not be read to the end, with
# `file_error` saying how; 2 it could not be opened; 3 it holds a NUL, which no
# filename and no `gitdir:` line can, so it is a refusal at every call site. THE
# NUL IS A STATUS AND NOT A FLAG: as a flag it was set correctly and one of the
# three callers never looked at it.
#
# ONE OPEN OF THE CALLER'S PATH, BY THIS SHELL, and everything parsed afterwards
# is the private copy: a path is not a value, and a check on bytes that are then
# re-read is a check on bytes nobody parsed. `cat` copies from the descriptor
# this shell already opened and opens nothing itself, so no rename can put a
# different inode behind it -- and a read that fails is ITS non-zero status,
# where `read` reports a read error and end of input with the same 1.
file_bytes=''
file_error=''
read_file() {
  local path="$1" rc=0
  file_bytes=''
  file_error=''
  { exec 9< "$path"; } 2>/dev/null || return 2
  capture "$probe_dir/slurp" "$probe_dir/slurp.err" fd9 -- cat || rc=$?
  exec 9<&-
  if (( rc != 0 )); then file_error="$capture_error"; return 1; fi
  if (( capture_status != 0 )); then file_error="$capture_err"; return 1; fi
  if (( ${#capture_records[@]} > 0 )); then return 3; fi
  file_bytes="$capture_tail"
  return 0
}

# list_dir <directory>: its entry names, in `dir_entries`. Reached only where
# there is no repository over the listing, or where git records nothing at, under
# or above it. THE NAMES AND THE STATUS COME FROM ONE RUN OF ONE COMMAND, because
# they used not to: `ls` was run for its status and a GLOB supplied the names, so
# a directory made unreadable after `ls` had exited 0 expanded to nothing and
# conformed. `find -print0` answers both at once, and delimits names with the one
# byte a name cannot hold -- which `ls` cannot, writing one name per line where A
# NEWLINE IS LEGAL IN A FILENAME.
dir_entries=()
list_dir() {
  local dir="$1" record
  dir_entries=()
  # EVERY RELATIVE STARTING PATH IS PREFIXED WITH `./`, SO A PATH IS ALWAYS A PATH:
  # `find` reads a directory named `!` as its negation operator -- and ONLY a
  # relative one: a prefix on an ANCHORED spelling is no path at all. Both above.
  case "$dir" in
    /* | '\'* | [A-Za-z]:*) ;;
    *) dir="./$dir" ;;
  esac
  capture "$probe_dir/dir.out" "$probe_dir/dir.err" none -- \
    find "$dir" -mindepth 1 -maxdepth 1 -print0 || return 1
  if (( capture_status != 0 )); then capture_error="$capture_err"; return 1; fi
  # Every name `find` writes ends with a NUL, so bytes after the last one are a
  # name that arrived without its separator: a listing read in part.
  if [[ -n "$capture_tail" ]]; then
    capture_error='a name arrived without the separator after it'
    return 1
  fi
  if (( ${#capture_records[@]} > 0 )); then
    for record in "${capture_records[@]}"; do
      dir_entries[${#dir_entries[@]}]="${record##*/}"
    done
  fi
  return 0
}
# ==== AUDITED HELPERS END =====================================================

# normalise_listing_path <path>: the same path written one way, in
# `normalised_listing`. Empty components, `.` components and a trailing separator
# are removed, because `findings`, `findings/`,
# `findings/.`, `<repo>//findings` and `<repo>/./findings` are one
# listing and gave two answers: the last component decides what the path IS, and
# with `/.` appended the last component was `.`, so a committed symlink at
# `findings` conformed at exit 0 where the plain spelling refused it at
# exit 1.
#
# A `..` is NOT collapsed and is refused where it could matter. `a/b/..` is `a`
# only when `b` is a directory; when `b` is a symlink it is the link's parent, so
# reducing it lexically would answer about a path the caller did not name and
# resolving it on the filesystem would follow a link. A LEADING run of `..` is
# kept and allowed: it names the starting directory, which is above every
# component this judges.
normalised_listing=''
normalise_listing_path() {
  local path="$1" prefix='' parts='' component named=0
  normalised_listing=''
  [[ -n "$path" ]] || return 0
  if [[ "$path" == /* ]]; then
    prefix='/'
  fi
  while [[ -n "$path" ]]; do
    component="${path%%/*}"
    if [[ "$component" == "$path" ]]; then
      path=''
    else
      path="${path#*/}"
    fi
    case "$component" in
      ''|'.')
        continue
        ;;
      '..')
        if (( named )); then
          fail "findings listing '$1' holds a '..' after a named component.
  What that path names depends on whether the component before it is a
  directory or a symlink, so it is refused rather than guessed at: give the
  listing without '..', or as a path that begins with it."
        fi
        ;;
      *)
        named=1
        ;;
    esac
    if [[ -n "$parts" ]]; then
      parts="$parts/$component"
    else
      parts="$component"
    fi
  done
  if [[ -z "$parts" ]]; then
    if [[ -n "$prefix" ]]; then
      normalised_listing='/'
    else
      normalised_listing='.'
    fi
    return 0
  fi
  normalised_listing="$prefix$parts"
}

normalise_listing_path "$merge_base_findings"
merge_base_findings="$normalised_listing"
normalise_listing_path "$head_findings"
head_findings="$normalised_listing"
normalise_listing_path "$range_findings"
range_findings="$normalised_listing"

# The `.git` the walk below could not look at, named so the refusal can quote
# it. Set only on the way out at status 2, and read only there.
unexaminable_git=''

# gitdir_shaped <directory>: does it hold any of the three things a repository
# keeps and an empty directory named `.git` does not? This is asked only where
# git has ALREADY REFUSED to resolve the path, and it is what separates "there
# was nothing here to read" from "there is a repository here and its metadata
# cannot be read". `chmod 000 .git/HEAD` -- or `.git/objects`, or `.git/refs` --
# fails both discovery probes with the same 128 git uses for a directory that is
# not a repository at all, and the old test, that `.git/.` was accessible, was
# true throughout. An entry is looked for with `-e` OR `-L`, so a file this
# cannot read and a link with nothing at the end of it both count as there.
gitdir_shaped() {
  local dir="$1" entry
  for entry in HEAD objects refs; do
    if [[ -e "$dir/$entry" || -L "$dir/$entry" ]]; then
      return 0
    fi
  done
  return 1
}

# gitdir_pointer <bytes>: the path out of a `.git` FILE's `gitdir: <path>` line,
# or nothing when the file is not one. A carriage return is a line ending here
# for the same reason it is one everywhere else in this file.
gitdir_pointer() {
  local first="${1%%$'\n'*}"
  first="${first%$'\r'}"
  case "$first" in
    'gitdir: '*) printf '%s\n' "${first#gitdir: }" ;;
    *) ;;
  esac
}

# ==== THE WALK, AND THE SIX RULES EVERY SITE OF IT SATISFIES ==================
#
# FOUR WALKS CLIMB A PATH IN THIS FILE. `locate_listing`'s ENTER LOOP descends
# to the deepest ancestor of the listing it can stand in; `locate_listing`'s
# ASCENT climbs back out of it looking for a work tree; `repository_above` asks
# whether there was a repository for git to have failed ABOUT; and
# `enclosing_work_tree` looks for the work tree that CONTAINS another. Each one
# carried its own arithmetic and its own idea of where a path stops, and each
# round of repair taught ONE of them ONE more spelling: a bare repository, an
# unbounded ascent, a symlinked component, an anchored spelling, a backslash, a
# git directory that is not above what it records. FOUR OF THOSE SIX WERE
# INTRODUCED BY THE ROUND BEFORE THEM, and the round that named the pattern
# produced another instance of it.
#
# So what follows is not a seventh arm. It is the rule each site is supposed to
# satisfy, written down once, in one place, so that the next spelling is
# measured against a rule instead of against whichever case its round happened
# to be shown. The measurements that produced each rule stay at the site that
# made them; what is here is the rule.
#
# WHERE A SITE MUST DIFFER, THE RULE SAYS WHICH SITE AND WHY. One does, and it
# is named in rule 6.
#
# ---- RULE 1. A ROOT IS A PATH WHOSE SEPARATOR IS PART OF IT, AND WHICH
#      SEPARATORS DIVIDE A PATH IS DECIDED BY HOW IT WAS ROOTED -------------
#
# `/`, `C:/`, `C:\`, `\` and a UNC share `//server/share` are roots. `C:` and
# `findings` are not: they are drive- and directory-relative, and name whatever
# the current directory of that drive or that process happens to be.
#
# NO SITE TESTS WHICH PLATFORM IT IS ON, because the spelling already says. A
# path beginning with a backslash or with a drive designator is one WINDOWS
# rooted, and there both separators divide components; every other path reaching
# these walks was rooted with `/` -- by `$PWD`, by `--show-toplevel`, or by being
# written that way -- and there only `/` divides. A backslash is a LEGAL BYTE IN
# A POSIX FILENAME, so a rule that always spelled both would cut `/tmp/we\ird/x`
# at a directory that is not there. `path_parent` is the one place this is
# decided.
#
# THREE SITES TEST THE SAME THREE ARMS AND THEIR BODIES DIFFER, WHICH IS RIGHT
# AND IS WHY IT IS SAID HERE. `list_dir` asks whether a spelling can parse as a
# `find` expression, which is closed PER GRAMMAR and is the same answer for all
# three arms. `locate_listing` asks whether a spelling has a top of its own,
# which is closed PER PLATFORM, so the `/` arm is apart from the other two. THIS
# rule asks which bytes divide the components. One vocabulary, three questions,
# stated rather than left to whichever round met which spelling.
#
# ---- RULE 2. A STRIP THAT REMOVES NOTHING IS A TOP, WHATEVER ROOTED IT ------
#
# Running out of levels is the only absence any of these walks has, and it is
# one answer for a filesystem root, a drive root, a share root and a path that
# cannot be shortened at all. A walk that reads "did not shorten" as anything
# else does not terminate; a walk that reads it as "there is nothing above"
# without the strip having been attempted for ITS spelling reports an absence
# that is not one, which is the false green four of these rounds closed.
#
# ---- RULE 3. A STRIP THAT REMOVES THE LAST SEPARATOR RESPELLS A ROOT, IT DOES
#      NOT PRODUCE A NAME ---------------------------------------------------
#
# `/repo` shortens to `/` and never to the empty string; `C:/repo` to `C:/` and
# `C:\repo` to `C:\`, never to `C:`; `\Windows` to `\`. A root that loses its
# separator stops naming a root and starts naming a current directory, and both
# halves of that are measured: `git -C ''` is a documented no-op about the
# process's own directory, and `git -C C:` answers about the repository the
# drive is currently standing in. The share is the top of a UNC path, because
# `//server` names no directory on any host.
#
# ---- RULE 4. THE CALLER ROOTS A PATH. NO WALK EVER DOES --------------------
#
# Every walk here requires a path that already has a top to stop at, and none of
# them may supply one: a walk is handed paths from two sources -- the caller's
# spelling and git's answers -- and it cannot tell them apart, so a walk that
# rooted what it was given would join `$PWD` onto the native `C:/…` that
# `--show-toplevel` returns on Windows and produce a path naming nothing. That
# was measured as a clean standalone repository going from `conforms` to a
# refusal with nothing native anywhere in the caller's input.
#
# So there is exactly ONE place a caller's spelling is rooted -- `locate_listing`,
# which knows how its path was written -- and git's answers are rooted already.
# A ROOTING THAT DOES NOT PRODUCE A ROOT IS NOT ONE: the shell's own directory
# is the only thing this has to root against, and if it is not itself a rooted
# path then nothing relative to it can be walked and the run is refused rather
# than walked from a guess. `${PWD:-.}` was such a guess -- a `.` fallback is
# the one unrooted spelling that could reach these walks -- and a leading run of
# two separators is the other, because rule 1 reads it as a UNC share and stops
# two components down. Both are closed at that one site.
#
# ---- RULE 5. GIT ANSWERS TWO DIFFERENT KINDS OF QUESTION, AND ONLY ONE KIND
#      IS AUTHORITY ABOUT WHERE THE LISTING IS ------------------------------
#
# ABOUT THE LISTING: `--is-inside-work-tree`, `--is-inside-git-dir` and
# `--show-toplevel` are answers about the directory git was pointed at. They may
# be read as statements about where that directory sits.
#
# ABOUT GIT'S METADATA: `--absolute-git-dir` and `--git-dir` say where the
# repository's own directory is, and METADATA IS NOT A CONTAINER. A `.git` FILE
# is a pointer and points anywhere; `git init --separate-git-dir` puts the
# directory on another filesystem entirely. A canonical metadata path need not
# be an ancestor of the listing, and reading it as one is how the round before
# this reintroduced the false green it had just closed.
#
# So a metadata answer becomes an answer about the listing only when a LISTING
# answer says it contains the listing, and that is `--is-inside-git-dir`. An
# EXPORTED `GIT_DIR` used to be the interesting case of this -- it makes
# `--absolute-git-dir` answer the pinned directory wherever the anchor is, and
# `--is-inside-git-dir` is `false` there for exactly the reason the hop must not
# fire -- and it is no longer reachable: the pins are unset at the top of this
# file, so every answer below is about the path git was pointed at.
#
# AND A STATUS IS NOT AN ANSWER EITHER, which is the same rule about the other
# half of what git returns: an empty success is not evidence of absence, and
# `repository_above` -- not git's exit status and not git's words -- is what
# separates "there is no repository" from "there is one this cannot examine".
#
# ---- RULE 6. THE PHYSICAL CHAIN FINDS THE REPOSITORY, THE WRITTEN CHAIN NAMES
#      THE LISTING, AND THEY MEET AT THE LISTING'S OWN ROOT -----------------
#
# Finding a repository means ENTERING directories, which follows links; naming
# the listing means taking the CALLER'S OWN COMPONENTS, which does not. The two
# chains are matched at one point and by INODE: the work tree's root against the
# caller's prefixes. Below that point the caller's spelling is the authority --
# a `findings` that is a link to `saved-findings` is recorded under the name the
# caller wrote and not under the one the link lands on -- and above it the
# caller wrote nothing at all.
#
# THE SITE THAT DIFFERS IS THE GITLINK ASCENT, AND THE DIFFERENCE IS EXACTLY
# "THE CALLER WROTE NO NAME HERE". When nothing in the listing's own repository
# names it, authority moves to a work tree ABOVE that root and the listing must
# be named in THAT index. Where the caller's components reach the new root they
# still decide, because the index records what they wrote and not what a link
# lands on. Where a component was a symlink OUT of the written tree they do not
# reach it and the caller named nothing inside it at all -- and there, and only
# there, the name is git's own spelling of the listing root within that
# repository, which is the segment `records_path` has just matched. Refusing
# instead was measured as two answers for one directory.
#
# =============================================================================

# path_parent <path>: the same path ONE COMPONENT SHORTER, in `parent_path`, or
# 1 where it cannot be shortened at all -- the top of whatever rooted it, which
# is the only absence any walk in this file has.
#
# RULES 1, 2 AND 3 ARE DECIDED HERE AND NOWHERE ELSE, and this is where their
# measurements are. There were four copies of this arithmetic and they had been
# repaired one spelling at a time: `repository_above`, `enclosing_work_tree` and
# `locate_listing`'s two walks each wrote their own `${x%/*}`, and each round
# taught ONE of them ONE more spelling: round 4 gave two of them a drive root,
# round 6 gave the anchor an anchored set, and the ascent was still stripping a
# FORWARD SLASH ONLY. On `C:\repo\findings` or `\\server\share\findings` that
# removes NOTHING, so the strip did not shorten the path, the walk read "did not
# shorten" as "is a top", and the ascent never ran -- the same false green the
# forward-slash spelling had before round 6, on the arm nobody had been shown
# yet. One rule in one place is what stops a fourth spelling being a fourth
# round, and it is the rule these four sites now share.
#
# WHICH SEPARATORS A PATH IS WRITTEN WITH IS DECIDED BY HOW IT IS ROOTED, and
# that needs no platform test. A BACKSLASH IS A LEGAL BYTE IN A POSIX FILENAME,
# so a class that always spelled both would answer `/tmp/we\ird/x` with `/tmp/we`
# -- a directory that is not there, which `repository_above` reads as metadata it
# cannot examine and REFUSES, a false red on an ordinary POSIX listing. A path
# that begins with a backslash or with a drive designator is one WINDOWS rooted,
# and only there do both separators divide components; every other path reaching
# these walks was rooted with `/`, by `$PWD` or by `--show-toplevel` or by being
# written that way.
#
# THE THREE ARMS ARE RULE 1'S AND THE THREE SITES THAT TEST THEM DO NOT HAVE THE
# SAME BODY, which is stated there. What matters here is the reason this one's
# differs: `locate_listing`'s arms are closed PER PLATFORM, so `\…` and `C:…` go
# together and `/` is apart -- which is the `-ef` test it makes -- where this
# rule's question, which bytes divide the components, puts `/` with neither.
#
# A ROOT IS SPELLED WITH ITS OWN SEPARATOR AND IS A TOP. `/repo` shortens to `/`,
# `C:/repo` to `C:/`, `C:\repo` to `C:\` -- never to `C:`, which names the
# drive's CURRENT directory -- and `\Windows` to `\`. Executed natively on
# Windows Server 2025 from inside a clean repository directly under `C:/`: `git
# -C C: rev-parse --show-toplevel` exits 0 and answers THAT REPOSITORY, where
# `git -C C:/ rev-parse --is-inside-work-tree` exits 128, so a walk that landed
# on `C:` read the repository as its own container and refused it. The POSIX half
# is not hypothetical either: `/repo` strips to the EMPTY STRING, and `git -C ''`
# is a documented no-op that answers about the process's own current directory.
# A root that loses its separator stops naming a root.
#
# AND A PATH WITH NO SEPARATOR LEFT TO STRIP IS A TOP because it cannot be
# shortened at all: `C:`, `.` and `findings` are each drive- or
# directory-relative, and respelling any of them as a root would move the
# question to another directory -- this defect the other way round.
#
# WHICH IS WHY THE RESPELLING IS ASKED OF A NATIVE PATH AND NOT OF EVERY PATH.
# What is left when the last separator goes is a root when there is nothing
# before it -- `/repo` -- and, on a WINDOWS-rooted path, when what is left holds
# no separator, which there is exactly the drive designator: a `\`-rooted path
# leaves either nothing or something with a separator in it, and a `C:`-rooted
# one leaves `C:` or nothing. On a `/`-rooted path the same test would respell
# the ordinary relative `p` in `p/q` as `p/`, which names the same directory and
# is merely a spelling -- but it is a spelling this hands to git, and a rule that
# is exact costs nothing over one that is nearly right.
#
# AND A UNC PATH'S TOP IS ITS SHARE, which is the one place the arithmetic alone
# gets it wrong. `\\server\share` shortens to `\\server`, which names no
# directory on any host: `repository_above` cannot stat it, reads that as a
# `.git` it cannot examine, and refuses -- so an ordinary listing on a share,
# outside any repository, would go from the filesystem's answer to a refusal. The
# share IS the top. Both spellings arrive: a caller writes `\\server\share\…`
# and git answers `//server/share/…`.
#
# A TRAILING SEPARATOR IS NOT A COMPONENT, because one directory must not have
# two verdicts. `normalise_listing_path` takes it off a `/` spelling before any
# of this, and knows no other separator, so `C:\repo\findings\` would otherwise
# have reached here as a path with an empty last component and been read as a
# root -- the ascent skipped, on a spelling of a listing whose other spelling
# ascends. It comes off here while something with a separator in it is left,
# which is what keeps `/`, `C:\` and `\` spelled as the roots they are.
#
# AND TWO WALKS IN THIS FILE DO NOT COME THROUGH HERE, WHICH IS A DIFFERENT
# DOMAIN AND NOT A MISSED SITE. `records_path` and `recorded_kind_of` each climb
# their argument with `anc="${anc%/*}"`, and what they climb is A GIT INDEX PATH:
# every level goes straight to `ls-files -- ":(literal)$anc"`, git records index
# entries with `/` and no other separator, and both arguments are built that way
# -- `locate_listing` splits the caller's spelling on `/` alone to make
# `listing_relpath`, and the other is one `--show-toplevel` answer with another
# stripped off its front, which git writes with `/` on every platform, Windows
# included. THIS rule is for NATIVE spellings, the ones a caller or a filesystem
# wrote, which is exactly what its `'\'*` and `[A-Za-z]:*` arms are testing for.
#
# APPLYING IT THERE WOULD SKIP AN ANCESTOR THE INDEX CAN HOLD, and that is the
# reason rather than the tidiness. Driven directly against this function:
# `c:/sub` answers `c:/`, where the index walk answers `c:` -- a directory named
# `c:` is an ordinary tracked path with its own fixtures in this suite, and `c:/`
# is an entry no index holds, so the ancestor would be asked about under a name
# that cannot match and the walk would end a level early. `\weird` answers `\`
# where the index walk correctly stops, there being no ancestor: `\weird` is ONE
# component of a POSIX path and the backslash in it divides nothing. For every
# ordinary path the two agree -- `findings/deeper` gives `findings` either way --
# and they part exactly where the native rule reads a separator the index does
# not have.
parent_path=''
path_parent() {
  local path="$1" seps='/' nots='[!/]' native=0 tail upto stem
  parent_path=''
  case "$path" in
    '\'* | [A-Za-z]:*) native=1 seps='[/\\]' nots='[!/\\]' ;;
  esac
  while [[ "$path" == *$seps ]]; do
    stem="${path%?}"
    case "$stem" in
      *$seps*) path="$stem" ;;
      *) break ;;
    esac
  done
  tail="${path##*$seps}"
  [[ -n "$tail" && "$tail" != "$path" ]] || return 1
  upto="${path%"$tail"}"
  stem="${upto%?}"
  case "$stem" in
    $seps$seps$nots*)
      case "${stem#??}" in
        *$seps*) ;;
        *) return 1 ;;
      esac
      ;;
  esac
  if [[ "$stem" == *$seps* ]]; then
    parent_path="$stem"
  elif [[ -z "$stem" ]] || (( native )); then
    parent_path="$upto"
  else
    parent_path="$stem"
  fi
  return 0
}

# repository_above <directory>: is there a repository for git to have failed
# ABOUT? A `.git` at that directory or at any ancestor, and `git rev-parse
# --resolve-git-dir` -- which answers by EXIT STATUS, prints what this never
# reads, and needs no config, so it still says yes for the repository whose
# config git could not read -- deciding whether each one is a repository at all.
# Asking git rather than `[[ -e ]]` is what keeps an empty directory named
# `.git` from being one: a stray /tmp/.git would otherwise refuse every by-hand
# listing under /tmp, and that is a false red on a legitimate branch.
#
# RULE 5'S SECOND HALF: A STATUS IS NOT AN ANSWER, SO THE ANSWER IS ONE OF
# THREE AND NEVER ONE OF TWO. 0 a repository, 1 none, and
# 2 "there is a repository here and this cannot examine it". Treating every
# unsuccessful resolution as an absence is the discarded read failure one level
# up, one level down, and it has now been measured four ways: an unreadable
# `.git` FILE, an unreadable `.git` DIRECTORY, an unreadable `HEAD`, `objects` or
# `refs` INSIDE a `.git` this can enter perfectly well, and a `.git` FILE that
# reads perfectly and names a gitdir behind an unsearchable `.git/worktrees`.
# Metadata that is MISSING may fall back; metadata that CANNOT BE EXAMINED must
# refuse.
#
# WHICH OF THOSE THREE IT IS, IS NOT READ OUT OF GIT'S MESSAGE. Every failure
# here is exit 128 whatever the reason -- `not a gitdir` for a nonexistent
# `.git`, for an empty directory named `.git`, for an unreadable `.git` DIRECTORY
# and for a `.git` whose HEAD cannot be read alike -- and git's words quote the
# caller's own pathname, which is how an earlier repair was defeated. So the
# third answer comes from THIS asking the filesystem the two questions it can
# answer for itself: can the thing named `.git` be looked into or read at all,
# and if it can, does it hold what a repository holds?
#
# A `.git` FILE THAT NAMES A GITDIR AND THAT GIT WOULD NOT RESOLVE IS
# UNEXAMINABLE OUTRIGHT. That is the fourth shape and the one `[[ -d ]]` could
# not see: with the main repository's `.git/worktrees` unsearchable, the linked
# worktree's `.git` file reads perfectly, names its gitdir, and `[[ -d <target>
# ]]` is FALSE -- not because the target is absent but because nothing may stat
# through the directory above it. The two cases are indistinguishable from here
# and only one of them is an absence, so neither is treated as one: git resolves
# a healthy `.git` file, and a refusal on one that names a gitdir is a repository
# this cannot read.
#
# AND A PINNED ENVIRONMENT IS NOT ONE OF THE THREE, because this walk never sees
# one. The line that stood here answered YES for any `GIT_DIR` or `GIT_WORK_TREE`
# in the environment -- an index the walk cannot reach is a repository in play --
# and that is right for `locate_listing`, which asks whether git's failure AT THE
# LISTING may be read as an absence, and wrong for `enclosing_work_tree`, which
# asks whether a work tree CONTAINS this one: a work tree the caller selected is
# not a container of itself, and a clean standalone repository spelled `.` was
# refused for it. Both readings are gone with the pins, which are unset at the
# top of the file where nothing has to remember which question is being asked --
# and the repository they name is asked about by git, and never by this walk.
#
# RULE 4: THE PATH MUST ARRIVE ROOTED AND THIS NO LONGER ROOTS IT, because the
# join it used to make was `${PWD%/}/$dir` for anything not beginning with `/` -- true of
# every path a POSIX caller writes, and FALSE of the native `C:/…` that
# `rev-parse --show-toplevel` answers with on Windows. The ascent then handed this
# such a parent and the join made `/c/…/repo/C:/…`, which names nothing, so the
# walk reported a `.git` it could not examine and the run refused: a CLEAN
# STANDALONE REPOSITORY, one committed finding at its root, spelled `.`, went from
# `conforms` to exit 1 -- and nothing the caller wrote was native. Measured in Git
# Bash on Windows Server 2025, bash 5.2.37, git 2.50.1.windows.1: exit 1 `git
# could not say whether 'C:/Users/…' is inside a work tree` at the previous head,
# exit 0 `conforms` with the join gone.
#
# Sanitising what a CALLER passes in does not reach what GIT hands back, so the
# join moved to the one caller that knows how its path was spelled rather than
# being taught a second spelling here. `locate_listing` roots the caller's anchor
# once, against the same anchored set list_dir tests, and `enclosing_work_tree`
# walks what `--show-toplevel` answered. Both are rooted before they arrive.
#
# THE WALK THEN NEEDS A ROOT IT CAN RECOGNISE that is not `/`: stripping a
# component off `C:` leaves `C:`, so the `== /` test never fires and the loop
# would not end. A strip that does not shorten the path IS the root of whatever
# rooted it, and that is the second test below. Measured by driving this function
# alone with `C:/y` under a stubbed `git_probe`: it returns 1, and with that test
# removed it does not return at all.
repository_above() {
  local dir="$1" gitdir pointer parent
  # The path is NOT resolved through `cd -P`: that costs a subshell, and
  # `/proc/self` -- a listing the fixtures use precisely because every read of it
  # fails -- resolves there to the SUBSHELL'S pid, a directory that is gone
  # before the next command runs, which turned a readable listing into "git could
  # not say".
  #
  # `-e`, `-d` and `-f` on `<level>/.git` FOLLOW a link at <level>, so a
  # repository at any level this path names is still seen. One above a link's
  # TARGET and not above the link itself is not -- and cannot matter: no index in
  # it can hold an entry named by this path, so locate_listing refuses that path
  # whether or not this walk found the repository.
  while :; do
    git_probe '0,128' -- rev-parse --resolve-git-dir "$dir/.git"
    if (( probe_status == 0 )); then
      return 0
    fi
    # Git said no. This level is an ABSENCE only where this can see that there
    # was nothing to read. The tests are attempts and not permission bits: `-e
    # <dir>/.` needs search on the directory, and the open needs read on the
    # file, which is what git needed and did not get.
    if [[ ! -e "$dir/." ]]; then
      unexaminable_git="$dir"
      return 2
    fi
    gitdir="$dir/.git"
    if [[ -d "$gitdir" ]]; then
      if [[ ! -e "$gitdir/." ]] || gitdir_shaped "$gitdir"; then
        unexaminable_git="$gitdir"
        return 2
      fi
    elif [[ -f "$gitdir" ]]; then
      # EVERY STATUS read_file ANSWERS WITH IS CONSUMED HERE, and `if !` is what
      # consumes them: 1 unreadable, 2 unopenable and 3 a NUL in the bytes are
      # each metadata this cannot examine. The third was a FLAG read_file set
      # correctly and this ignored: a NUL appended to a linked worktree's `.git`
      # made both discovery probes exit 128, the pointer read as empty, the walk
      # went on up and found no repository, and the filesystem then answered for
      # a listing whose index still recorded the twin -- exit 0 `conforms`, with
      # nothing on stderr.
      if ! read_file "$gitdir"; then
        unexaminable_git="$gitdir"
        return 2
      fi
      pointer="$(gitdir_pointer "$file_bytes")"
      if [[ -n "$pointer" ]]; then
        unexaminable_git="$pointer"
        return 2
      fi
    elif [[ -e "$gitdir" || -L "$gitdir" ]]; then
      # Something is there, git would not resolve it, and this cannot say what
      # it is. That is not an absence either.
      unexaminable_git="$gitdir"
      return 2
    fi
    # RULE 2. Running out of levels is the only absence, and `path_parent` is
    # what says where the levels stop -- for every separator, on every platform,
    # in the one place all four walks in this file share. A filesystem root, a drive
    # root, a share root and a path that cannot be shortened at all are one
    # answer here, because running out of levels is running out of levels however
    # the path was rooted.
    path_parent "$dir" || return 1
    dir="$parent_path"
  done
}

# THE WORLD A LISTING IS ANSWERED IN, decided once per listing.
#
#   records     it is inside a work tree. `listing_relpath` names it FROM
#               `listing_toplevel`, and git's records are the whole answer.
#   filesystem  there is no repository over it, so the filesystem is the whole
#               of the evidence there is.
#
# THE REPOSITORY IS FOUND ON THE FILESYSTEM AND THE PATH IS NAMED LEXICALLY, and
# those two halves are why an ancestor that is a symlink can no longer change an
# answer. Finding it means entering a directory, which follows links; naming the
# listing means taking the caller's own components, which does not. With
# `findings` renamed to `saved-findings` and a link left in its place -- or an
# ancestor of a by-hand listing linked the same way -- and the index untouched,
# entering `findings` lands in `saved-findings` -- where git records
# nothing -- while the path the caller NAMED is `findings`, which the
# index records a finding under. Asking git from inside the link answered the
# first and the trees answer the second, and that disagreement was a P1. The
# work tree's root is matched against the caller's components by INODE and not
# by name, so `/tmp` being a link on macOS, or a listing reached through a link
# ABOVE the repository, costs nothing: those are the same directory.
listing_world=''
listing_toplevel=''
listing_relpath=''
# The shell's own directory, rooted -- `locate_listing` sets it, and every chain a
# listing is named along starts from it.
here=''

# resolve_deployment: the repository `GIT_DIR`, `GIT_WORK_TREE` and `GIT_INDEX_FILE`
# name, AS GIT RESOLVES IT from the caller's own directory with the names put back
# exactly as they were exported -- `deployment_git_dir`, `deployment_top` and
# `deployment_index`, three absolute paths git printed -- and `deployment_resolved`
# set only where git printed all three. Where it could not, `deployment_said` is what
# it said. Asked once, and only when one of the names was exported; the environment
# section at the top of this file is why, and what is done with the answer.
#
# NOTHING HERE READS A VALUE. Git takes a relative `GIT_DIR` from the directory it is
# run in -- this one, since nothing below the top ever changes it -- takes `.` and a
# trailing `/.` as the directory they name, takes a git directory with no work tree
# as rooted wherever it is asked from, and takes a relative `GIT_INDEX_FILE` from the
# work tree's top when it is run inside the work tree and from where it is run when it
# is not. Each of those was measured at git 2.43.0, and each is git's to decide; the
# three answers are what it decided.
deployment_resolved=0
deployment_git_dir=''
deployment_top=''
deployment_index=''
deployment_said=''
resolve_deployment() {
  local answer
  if (( environment_git_dir_named )); then export GIT_DIR="$environment_git_dir"; fi
  if (( environment_work_tree_named )); then export GIT_WORK_TREE="$environment_work_tree"; fi
  if (( environment_index_file_named )); then export GIT_INDEX_FILE="$environment_index_file"; fi
  git_probe '0,128' -- rev-parse --absolute-git-dir
  deployment_git_dir="$probe_text"
  if (( probe_status == 0 )); then
    git_probe '0,128' -- rev-parse --show-toplevel
    deployment_top="$probe_text"
  fi
  if (( probe_status == 0 )); then
    git_probe '0,128' -- rev-parse --path-format=absolute --git-path index
    deployment_index="$probe_text"
  fi
  deployment_said="$probe_stderr"
  unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE
  # EACH ANSWER IS A ROOTED PATH OR IT IS NOT AN ANSWER. Inside a repository `rev-parse`
  # ECHOES an option it does not know and exits 0 -- measured at git 2.43.0 with an
  # invented `--path-formatx=absolute`, printed back ahead of the path -- so a git
  # too old for `--path-format` would answer the index as two lines, the first of
  # them the option, and a path exported from that would read an index that is not
  # there: an empty ledger, which is the substitution this gate is about.
  #
  # WHAT TELLS THAT FROM A PATH IS WHERE THE ANSWER BEGINS, NOT WHETHER IT HOLDS A
  # NEWLINE. The guard that stood here refused any answer holding one, and a newline is
  # a legal byte in a path: a clean deployment whose git directory is `meta<LF>repo.git`,
  # or whose `GIT_INDEX_FILE` is `index<LF>copy`, resolves at exit 0 for all three asks
  # and `ls-files` records its committed finding, and it was refused as a repository
  # git could not resolve -- `231c1aad` exit 0, `e3a91ff3` exit 1. All three asks answer
  # an ABSOLUTE path, and an option echoed ahead of one begins with `-`, which roots
  # nothing. So each answer must begin with a root -- `/`, a backslash or a drive
  # designator, the spellings git roots a path with here and on Windows -- and whatever
  # follows is the path's own bytes.
  (( probe_status == 0 )) || return 0
  for answer in "$deployment_git_dir" "$deployment_top" "$deployment_index"; do
    case "$answer" in
      /* | '\'* | [A-Za-z]:*) ;;
      *) return 0 ;;
    esac
  done
  deployment_resolved=1
}

# ledger_probe <expected-statuses> -- <git arguments>: `git_probe`, reading the
# records of the repository the environment names while `ledger_is_deployment` is
# set -- with the three names set to what `resolve_deployment` heard git answer, never
# to what the caller spelled -- and with them cleared otherwise. `recorded_tree` and
# `recorded_kind_of`, which read the ledger a listing is named in, go through here.
# Every probe that asks WHICH repository answers -- discovery, and the ascent's
# `records_path` over a repository found above a work tree -- runs cleared, and
# never through here; and none of them is asked on the named repository's behalf, so
# nothing between `name_listing` setting this flag and `judge_in_deployment` reading the
# named records clears it.
ledger_is_deployment=0
ledger_probe() {
  if (( ledger_is_deployment )); then
    export GIT_DIR="$deployment_git_dir" GIT_WORK_TREE="$deployment_top" GIT_INDEX_FILE="$deployment_index"
  fi
  git_probe "$@"
  unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE
}

# recorded_tree <work-tree root> <path within it>: does the index record ENTRIES
# UNDER that path -- is it a DIRECTORY in the ledger? A path the index records AT
# its own name is a blob and no directory, whatever the checkout materialised
# there; a path it records nowhere is not a directory of the ledger's either.
recorded_tree() {
  local where="$1" rel="$2" record name
  ledger_probe '0' -- -C "$where" ls-files -sz -- ":(literal)$rel"
  (( ${#probe_records[@]} > 0 )) || return 1
  for record in "${probe_records[@]}"; do
    name="${record#*$'\t'}"
    if [[ "$name" == "$rel" ]]; then
      return 1
    fi
  done
  return 0
}

# enclosing_work_tree <work-tree root> <listing, for the message>: the root of
# the work tree that CONTAINS that one, left in `enclosing_root`, or the empty
# string where there is none. The answer is 0 or a REFUSAL: 1 says whether there
# is one is NOT KNOWN, and that is never read as an absence.
#
# WHY THE QUESTION IS PUT TO THE PARENT DIRECTORY AND NOT TO GIT'S SUBMODULE
# QUERY. `rev-parse --show-superproject-working-tree` answers "which repository
# records this one" in a single call, and answers it EMPTY for three different
# worlds: there is no repository above; there is one and it records nothing
# here; and there is one whose index could not be read. Measured on a
# superproject recording `findings` at mode 160000, with `chmod 000` on its
# `.git/index`: `git -C <super> ls-files -s` exits 128 `Permission denied`, that
# query exits 0 with EMPTY STDOUT AND EMPTY STDERR, and the listing was then
# answered out of the submodule's own index -- exit 0 `conforms`, on the
# checkout the same validator refuses at exit 1 the moment the index is readable
# again. THAT QUERY'S SUCCESSFUL EMPTY ANSWER IS INSUFFICIENT: an empty success
# is not evidence of absence, which is the shape a producer's exit status not
# being evidence its output was consumed already has.
#
# So the question is put to two things that FAIL when the look fails. Git's own
# discovery from the parent directory says where the containing work tree is and
# exits non-zero when it cannot say; `repository_above` then decides whether
# that non-zero is an absence, and decides it from the FILESYSTEM rather than
# from git's status -- it is the helper that already separates "no repository"
# from "a repository this cannot examine" in four measured shapes. `chmod 000`
# on the superproject's `.git` DIRECTORY rather than on its index is the second
# of those: discovery exits 128, `repository_above` answers 2, and this refuses
# where the submodule query answered empty and conformed.
enclosing_root=''
enclosing_work_tree() {
  local root="$1" listing="$2" parent above
  enclosing_root=''
  parent="$root"
  while :; do
    # RULE 2, and `path_parent` is the whole of
    # the bound. This walk carried its own arithmetic and its own root tests until
    # the round that found a THIRD spelling nobody's copy shortened; the rule, the
    # roots and their measurements are stated there once, for all four walks. What
    # matters here is that a top is a 0 and never a refusal: running out of levels
    # is running out of levels however the path was rooted.
    path_parent "$parent" || return 0
    parent="$parent_path"
    git_probe '0,128' -- -C "$parent" rev-parse --is-inside-work-tree
    if (( probe_status != 0 )); then
      above=0
      repository_above "$parent" || above=$?
      if (( above == 1 )); then
        return 0
      fi
      echo "branch-name-policy: git could not say whether '$parent' is inside a work" >&2
      if (( above == 2 )); then
        echo "  tree, and '$unexaminable_git' is there and cannot be examined, so" >&2
      else
        echo "  tree, and there is a repository at it or above it, so" >&2
      fi
      echo "  whether a repository above '$root' records '$listing' is not known." >&2
      echo "  That is refused rather than read as nothing being recorded above it," >&2
      echo "  which is the reading that let an unreadable index conform. '$branch'" >&2
      echo "  was not judged." >&2
      return 1
    fi
    # A `false` IS A REAL ANSWER AND IT IS NOT THE END OF THE ASCENT. It says
    # THIS PARENT has no work tree over it -- it is a bare repository, or the
    # inside of a `.git` -- and the reading that ended the walk there added a
    # clause git had not said: that nothing ABOVE it records the listing either.
    # A bare repository can sit inside a superproject that does. Measured with
    # `findings` recorded at 160000, an ignored bare repository at
    # `findings/bare.git` and an ordinary repository holding a matching finding
    # at `findings/bare.git/nested`: the walk stopped at the bare one, the
    # listing conformed at exit 0, and the same commit's three tree listings
    # refused it at exit 1 -- and renaming `bare.git/HEAD` away, which changes
    # nothing about what any repository RECORDS, flipped the answer to the
    # refusal. A file that merely makes a directory LOOK bare decided it.
    #
    # So the probe moves up a level and asks again. The half the wrong reading
    # got right is kept whole: an absence is not a failure to look, so a `false`
    # never becomes a refusal. It is simply not an answer about anything above.
    [[ "$probe_text" != true ]] || break
  done
  git_probe '0' -- -C "$parent" rev-parse --show-toplevel
  if [[ -z "$probe_text" ]]; then
    echo "branch-name-policy: git says '$parent' is inside a work tree and did not say" >&2
    echo "  where its root is, so whether that repository records '$listing' cannot" >&2
    echo "  be worked out. '$branch' was not judged." >&2
    return 1
  fi
  # EVERY STEP MOVES STRICTLY UPWARDS or the walk that calls this is not bounded:
  # the answer is the work-tree root that CONTAINS the one asked about, so a
  # reply that is not a proper ancestor is refused rather than followed. `/` is
  # spelled its own way and is tested first: it contains every other root, and
  # `/` followed by a component is `//...`, which matches nothing -- a work tree
  # at the filesystem root would otherwise be refused as not containing what it
  # plainly contains. `$root` is never `/` here; that returned above.
  if [[ "$probe_text" == / ]]; then
    enclosing_root="$probe_text"
  else
    case "$root" in
      "$probe_text"/?*) enclosing_root="$probe_text" ;;
      *)
        echo "branch-name-policy: git says the work tree at '$root' is inside the one at" >&2
        echo "  '$probe_text', which does not contain it, so which repository records" >&2
        echo "  '$listing' is not known. That is refused rather than answered from" >&2
        echo "  whichever index is nearest. '$branch' was not judged." >&2
        return 1
        ;;
    esac
  fi
  return 0
}

# records_path <work-tree root> <path within it>: do that repository's records
# NAME that path? 0 they do -- there is an entry AT it, an entry UNDER it, or a
# blob ABOVE it. 1 they say nothing about it at all. 2 the index could not be
# read, which is the caller's refusal and is never read as a 1: `ls-files` is
# enumerated as 0 AND 128 here for exactly the reason recorded_kind_of enumerates
# it as 0 alone -- a status that is not an answer must not become an absence.
#
# IT IS recorded_kind_of'S QUESTION ASKED OF ANOTHER REPOSITORY, and the ancestor
# half is counted the way that function counts it: an ancestor the records hold
# ENTRIES UNDER is a directory of that ledger's and says nothing about a
# repository somebody nested inside it, while an ancestor recorded AT ITS OWN
# NAME is a blob, and no entry of that ledger is named by a path through it.
#
# THE ANCESTOR WALK IS OVER AN INDEX PATH, which is why it shortens with
# `${anc%/*}` and not through `path_parent` -- the two domains, and what the
# native rule would do to `c:/sub` here, are in that function's header.
records_path() {
  local where="$1" rel="$2" record name anc
  git_probe '0,128' -- -C "$where" ls-files -sz -- ":(literal)$rel"
  if (( probe_status != 0 )); then
    return 2
  fi
  (( ${#probe_records[@]} == 0 )) || return 0
  anc="$rel"
  while [[ "$anc" == */* ]]; do
    anc="${anc%/*}"
    git_probe '0,128' -- -C "$where" ls-files -sz -- ":(literal)$anc"
    if (( probe_status != 0 )); then
      return 2
    fi
    (( ${#probe_records[@]} > 0 )) || continue
    for record in "${probe_records[@]}"; do
      name="${record#*$'\t'}"
      if [[ "$name" == "$anc" ]]; then
        return 0
      fi
    done
    return 1
  done
  return 1
}

locate_listing() {
  local path="$1" anchor entered=0 said top above=0 hopped=0
  listing_world=''
  listing_toplevel=''
  listing_relpath=''
  ledger_is_deployment=0
  # An ANCHOR to ask git from: the deepest ancestor of the listing this can
  # enter. Entering is a test and nothing else -- git chdirs for itself and
  # resolves its own physical path -- so no resolved path is carried between
  # commands, which is what `/proc/self` breaks.
  #
  # IT IS ROOTED ONCE, HERE, AND THE ANCHORED SET IS NOT THE ONE `list_dir` TESTS.
  # The ascent below and `repository_above` both need a path with a top to stop
  # at, and both used to be handed the caller's own spelling and join `$PWD` onto
  # anything not beginning with `/` -- which is every path a POSIX caller writes,
  # and NOT the native `C:/…` a Windows caller may write or git may answer with.
  # One join, in the one place that knows how the path was spelled.
  #
  # THE TWO FUNCTIONS ASK DIFFERENT QUESTIONS AND BORROWING THE ANSWER WAS THE
  # DEFECT. `list_dir` asks WHETHER A SPELLING CAN PARSE AS A `find` EXPRESSION,
  # and that is closed PER GRAMMAR: no token of find's begins with `/`, with a
  # backslash, or with a letter and a colon, on any platform, so leaving those
  # three arms unprefixed is right on both and costs nothing on POSIX, where
  # `./C:/x` names the same directory as `C:/x`. THIS asks whether a spelling HAS
  # A TOP OF ITS OWN, and that is closed PER PLATFORM: `C:/holder` and `\weird`
  # are anchored on Windows and are ORDINARY RELATIVE NAMES on POSIX. The same
  # three arms were written here, they matched and did nothing, and every such
  # POSIX listing was left UNROOTED -- so the ascent ran out of separators at
  # `C:` and reported no repository above a directory that has one.
  #
  # THAT WAS A FALSE GREEN AND THE PARAGRAPH THAT STOOD HERE DENIED IT. It said
  # the cost was "the ascent not reaching as far as it could, never an answer
  # taken from the wrong repository, because the walk that stops early reports NO
  # repository above and the listing keeps its own index". The last clause is
  # where it fails: a listing INSIDE A BARE REPOSITORY has no index of its own,
  # so "keeps its own index" degrades to "is answered by the filesystem", which
  # is the one world that counts names git records nothing for. Measured twice,
  # from opposite directions:
  #
  #   A plain directory `holder` inside an IGNORED BARE REPOSITORY named `C:`, in
  #   a work tree that records nothing under it, holding one finding that matches
  #   the branch: `C:/holder` exit 0 `conforms`, and the same directory spelled
  #   absolutely exit 1 `git records nothing at …`. Two spellings of one
  #   directory, two verdicts. It answers that way at `231c1aad` too, so the
  #   unrooted anchor did not introduce it -- it carried it forward.
  #
  #   A TRACKED `C:` holding two findings of one description, the second marked
  #   `skip-worktree` with its checkout copy removed and `.git/config` unreadable
  #   so discovery exits 128: `C:` exit 0 `conforms` where the records say `names
  #   2 findings`, the absolute spelling exit 1, and `231c1aad` exit 1. This one
  #   arrived with the join's move out of `repository_above`, which used to root
  #   `C:` on the way past; reversing that commit restores the refusal.
  #
  # THE JOIN IS MADE WHERE IT PROVABLY CHANGES NOTHING, and that needs no platform
  # test at all. `$anchor` and `${PWD}/$anchor` ARE THE SAME DIRECTORY exactly
  # when the spelling is relative, and the filesystem answers that: on POSIX
  # `C:/holder` is `${PWD}/C:/holder` and `-ef` says so, while on Windows no path
  # component may hold a `:` or a backslash, so the joined spelling names nothing
  # and `-ef` is false. The join can therefore only ever SUPPLY A TOP; it can
  # never move the anchor to another directory, which is what a bare join did to
  # the native spelling and what this arm doing nothing did to the POSIX one.
  #
  # A SPELLING THAT NAMES NOTHING IS LEFT AS IT WAS, and no answer rests on it:
  # the walk below may then stop early, but `read_listing` has no directory to
  # enumerate and refuses, where a false green needs a listing that is really
  # there. `-ef` stats in THIS shell, so `/proc/self` is the same directory in
  # both operands -- and reaches neither, being absolute.
  #
  # THE SHELL'S OWN DIRECTORY IS JOINED WITHOUT DOUBLING THE SEPARATOR, and that
  # is not tidiness. Run from `/`, `${PWD}/$path` is `//findings`, and a LEADING
  # RUN OF TWO SEPARATORS is how a UNC path is spelled -- `path_parent` reads
  # `//server/share` as a share root and stops there, so a join that manufactured
  # one would make `//a/b` a top and hide a repository at `/a`. A trailing
  # separator comes off `$PWD` instead; `/` becomes the empty string and the join
  # spells `/a/b`. `$PWD` is POSIX-spelled even in Git Bash, so `/` is the only
  # separator this has to take off.
  #
  # RULE 4'S SITE, AND A ROOTING THAT DOES NOT PRODUCE A ROOT IS NOT ONE. The
  # shell's own directory is the only thing there is to root against, and
  # `${PWD:-.}` stood here: a `.` fallback is the ONE UNROOTED SPELLING that
  # could reach these walks, and it reaches all four of them at once. Driven
  # through `locate_listing` with `git_probe` stubbed, a relative listing from
  # `/tmp` walks `[/tmp /]` and answers `filesystem`; with `here` a `.` the
  # enter loop shortens `./findings` to `.`, which is not an ancestor of the
  # listing at all, and the ascent has no top to stop at. The fallback cannot
  # fire in bash -- `$PWD` is repaired at startup to an absolute pathname of the
  # current directory, measured here with it unset, empty, relative and wrong,
  # all four answering `/tmp` -- so it defended nothing and contradicted the
  # rule. What replaces it is the rule: a shell whose own directory is not a
  # rooted path cannot root anything relative to it, and that is refused.
  here="$PWD"
  case "$here" in
    /* | '\'* | [A-Za-z]:*) ;;
    *)
      echo "branch-name-policy: the shell's own directory is '$here', which is not a" >&2
      echo "  rooted path, so '$path' cannot be rooted against it and the walk above it" >&2
      echo "  has no top to stop at. That is refused rather than walked from a guess." >&2
      echo "  '$branch' was not judged." >&2
      return 1
      ;;
  esac
  # AND A LEADING RUN OF TWO SEPARATORS IS THE OTHER UNROOTED SPELLING, because
  # rule 1 reads it as a UNC SHARE: `path_parent` answers `//tmp/findings` with
  # "this is a top", so from a current directory of `//tmp` the enter loop cannot
  # shorten past the listing itself and the run is refused as "no directory on
  # the way ... could be entered", where the same directory spelled `/tmp` walks
  # to `/` and is judged. It is collapsed here EXACTLY WHERE THE COLLAPSED
  # SPELLING IS THE SAME DIRECTORY, which is the test the join below makes for
  # the same reason and needs no platform test either: on POSIX `//tmp` IS
  # `/tmp` and `-ef` says so, while a real UNC share's first component names a
  # HOST, so `/server/share` names nothing and `-ef` is false. A share root
  # therefore keeps its run and stays the top rule 3 says it is.
  while [[ "$here" == //* ]]; do
    [[ "${here#/}" -ef "$here" ]] || break
    here="${here#/}"
  done
  while [[ "$here" == */ ]]; do
    here="${here%/}"
  done
  anchor="$path"
  case "$anchor" in
    /*) ;;
    .) anchor="${here:-/}" ;;
    '\'* | [A-Za-z]:*)
      if [[ "$anchor" -ef "$here/$anchor" ]]; then
        anchor="$here/$anchor"
      fi
      ;;
    *) anchor="$here/$anchor" ;;
  esac
  while :; do
    if ( CDPATH= cd -P -- "$anchor" ) 2>/dev/null; then
      entered=1
      break
    fi
    # RULE 2, THE SAME SHORTENING EVERY OTHER WALK HERE MAKES. This one used to have its
    # own, and its own was the one that read a path with no separator as `.` --
    # the shell's own directory, which is not an ancestor of the path at all. It
    # is unreachable now that the anchor is rooted above, and it was never the
    # right answer: running out of levels means no directory on the way to the
    # listing could be entered, which is the refusal below.
    path_parent "$anchor" || break
    anchor="$parent_path"
  done
  if (( ! entered )); then
    echo "branch-name-policy: no directory on the way to '$path' could be entered," >&2
    echo "  so whether it is inside a repository is not known. That is refused" >&2
    echo "  rather than judged by the filesystem, which cannot see a recorded mode." >&2
    return 1
  fi
  # THE SAME ASCENT enclosing_work_tree MAKES, AND FOR THE SAME REASON, because
  # the reading that ended that walk at a `false` ended this one there too and
  # the second was the same false green measured a second way: with `findings`
  # recorded at 160000, an ignored bare repository at `findings/bare.git` and a
  # PLAIN DIRECTORY at `findings/bare.git/holder` holding a matching finding --
  # no nested repository anywhere -- the listing conformed at exit 0 where the
  # same commit's three tree listings refused it at exit 1. A listing inside a
  # bare repository, or inside a `.git`, is named by no index of THAT repository;
  # a work tree ABOVE it may name it perfectly well, and here that one records a
  # gitlink over the whole path. So a `false` moves the question up a level
  # rather than handing the listing to the filesystem, and only running out of
  # levels is the absence the `filesystem` world is for.
  while :; do
    git_probe '0,128' -- -C "$anchor" rev-parse --is-inside-work-tree
    if (( probe_status != 0 )); then
      # git_probe is about to be called again and its answers are one set, so
      # git's words are kept here or lost.
      said="$probe_stderr"
      above=0
      repository_above "$anchor" || above=$?
      if (( above == 1 )); then
        listing_world=filesystem
        return 0
      fi
      echo "branch-name-policy: git could not say what it records for '$path':" >&2
      if [[ -n "$said" ]]; then
        indent "$said"
      fi
      if (( above == 2 )); then
        echo "  '$unexaminable_git' is there and cannot be examined, so whether this" >&2
        echo "  listing is inside a repository is not known either. Metadata that" >&2
        echo "  cannot be read is refused rather than read as metadata that is not" >&2
        echo "  there, because only the second may be judged by the filesystem --" >&2
        echo "  which cannot see a recorded mode at all." >&2
      else
        echo "  A listing inside a repository this cannot read is refused rather than" >&2
        echo "  judged by the filesystem, which cannot see a recorded mode at all." >&2
      fi
      return 1
    fi
    # Stdout alone, so the answer is `true` or `false` and nothing else: a warning
    # about some other file git could not read is on stderr and is not an answer.
    [[ "$probe_text" != true ]] || break
    # A `false` IS GIT SAYING WHERE IT IS, AND THE WRITTEN PARENT IS NOT WHERE GIT
    # WAS. This walk finds a repository by ENTERING directories and names the
    # listing LEXICALLY, and stepping to the written parent is right for the
    # second and wrong for the first: `git -C <path>` chdirs and resolves the path
    # PHYSICALLY, so where a component of the listing is a SYMLINK OUT OF THE
    # WRITTEN TREE the two chains part and the ascent walks up a tree git was
    # never in. Measured on this box: a work tree `$EXT` that ignores a bare
    # repository at `$EXT/bare.git`, a plain directory `$EXT/bare.git/holder`
    # holding a matching finding, and a plain directory `$W` -- in NO repository
    # -- holding a symlink `alias` to that bare repository. `alias/holder` from
    # `$W` conformed at EXIT 0, where the same directory spelled
    # `$EXT/bare.git/holder` refused at exit 1, and renaming `bare.git/HEAD` away
    # -- which changes nothing about what any repository RECORDS -- flipped it to
    # exit 1 and back again. That is the very defect the round before this closed
    # for a directly spelled path: a file that merely makes a directory LOOK bare
    # decided the verdict.
    #
    # So the hop is to GIT'S OWN POSITION. `--absolute-git-dir` answers where the
    # git directory it found physically IS -- `$EXT/bare.git` from both spellings
    # alike, and `<wt>/.git` for a path inside a non-bare `.git` -- and the ascent
    # continues from that directory's PARENT, which is `$EXT`, where
    # `--is-inside-work-tree` is `true` and both `HEAD` states then refuse alike.
    # The path carried is one GIT resolved and not one a subshell resolved, which
    # is the distinction this function's own header draws: `cd -P` in a subshell
    # answers `/proc/self` with the SUBSHELL's pid, a directory gone before the
    # next command runs.
    #
    # IT HAPPENS AT MOST ONCE, and that is the whole of the termination argument.
    # The lexical walk is bounded because every step shortens the path; a hop
    # shortens nothing, so it may not be the thing that repeats. It does not need
    # to be: `--absolute-git-dir` is CANONICAL, so the anchor after a hop holds no
    # symlink and its lexical parents are its physical ones. The written and
    # physical chains have met and cannot part again, and every later `false` is
    # the ordinary step above a bare repository or a `.git` -- which the lexical
    # walk already gets right, because that is what the round before this fixed.
    #
    # AND A GIT DIRECTORY IS NOT A CONTAINER, WHICH IS THE HALF THE ROUND THAT
    # WROTE THIS HOP HAD WRONG. `--absolute-git-dir` is RULE 5's second kind of
    # answer: it says where git's METADATA is, and metadata need not sit above
    # what it records -- `git init --separate-git-dir` puts it on another
    # filesystem, and a `.git` FILE is a pointer that points anywhere. Measured
    # here with git 2.43: a clean work tree `super` that IGNORES `findings/`,
    # `super/findings` initialised with `--separate-git-dir` at a directory
    # outside `super` whose `core.bare` is `true`, and one matching finding at
    # `super/findings/holder`. Git answers `false`, then names that EXTERNAL
    # directory; the hop followed its parent, lost `super`, found no repository
    # over what was left and let the filesystem answer -- exit 0 `conforms`,
    # where the same commit's three tree listings refuse at exit 1 `names no
    # finding`. The round that closed the false green reopened it on the arm
    # where git's metadata is not above the listing.
    #
    # SO THE HOP IS TAKEN ONLY WHERE GIT ALSO SAYS THE ANCHOR IS INSIDE THAT
    # DIRECTORY, and `--is-inside-git-dir` is that answer -- RULE 5's first kind,
    # about the listing rather than about the metadata. It is `true` for exactly
    # the case the hop exists for, a listing inside a bare repository or inside a
    # `.git` however it was spelled to get there, and `false` for a metadata
    # directory somewhere else, where the written parent is the only chain there
    # is and the lexical step below is right. It is also what makes the hop a
    # step UPWARDS: the anchor is at or below that directory, so the directory's
    # parent is strictly above the anchor.
    #
    # A PINNED ENVIRONMENT IS NOT A SECOND TEST HERE AND IS NOT A FIRST ONE
    # EITHER. The test that stood here was `repository_above`'s first line --
    # refuse to hop whenever `GIT_DIR` or `GIT_WORK_TREE` is exported -- then
    # became the special case of the rule above, and is now unreachable from
    # either direction: both pins, and `GIT_INDEX_FILE` with them, are unset at
    # the top of this file, because a verdict an exported variable can flip is
    # the "one directory, two answers" shape by another route. That was
    # `PR280-ENV-EXPORTED-WORK-TREE-REFUSES-A-VALID-CALLER`, filed as wanting a
    # reading of an explicitly selected work tree and repaired by giving the walk
    # no pin to read; the measurements are with the `unset`. WHAT WAS EXPORTED IS
    # STILL RECORDED, and it is handed back to GIT, once, by `resolve_deployment`:
    # the repository those names select is git's answer, and `judge_in_deployment`
    # judges the listing in it as the environment section at the top states. THIS
    # WALK NEVER READS IT, so discovery from the path is still discovery from the
    # path, which is what that judgement compares the named repository against.
    #
    # `/proc/self` does not reach here either: git exits 128 for it rather than
    # answering `false`, so the refusal above is what it gets, and the fixtures
    # pin that rather than leave it true by accident.
    if (( ! hopped )); then
      git_probe '0' -- -C "$anchor" rev-parse --is-inside-git-dir
      if [[ "$probe_text" == true ]]; then
        hopped=1
        git_probe '0' -- -C "$anchor" rev-parse --absolute-git-dir
        if [[ -n "$probe_text" ]]; then
          # The git directory's own parent. A git directory AT a top -- `/.git`
          # is the shape -- has nothing above it, and that is the same absence
          # running out of levels is.
          if ! path_parent "$probe_text"; then
            listing_world=filesystem
            return 0
          fi
          anchor="$parent_path"
          continue
        fi
      fi
    fi
    # THE PARENT, by rules 1 to 3 -- the one rule every walk in this file
    # shortens a path with -- and running out of levels is the only absence. The
    # work tree this lands on is git's own physical path while the caller's
    # components are matched against it BY INODE further down, which is rule 6:
    # the physical chain finds and the written chain names, and that is where
    # they meet.
    if ! path_parent "$anchor"; then
      listing_world=filesystem
      return 0
    fi
    anchor="$parent_path"
  done
  git_probe '0' -- -C "$anchor" rev-parse --show-toplevel
  top="$probe_text"
  if [[ -z "$top" ]]; then
    echo "branch-name-policy: git says '$path' is inside a work tree and did not say" >&2
    echo "  where its root is, so the path cannot be named in the index. '$branch'" >&2
    echo "  was not judged." >&2
    return 1
  fi
  name_listing "$path" "$top" path
}

# name_listing <listing> <work-tree root> <path|deployment>: the listing's name in
# that work tree's index, and the repository whose records answer for it, left in
# `listing_world`, `listing_toplevel` and `listing_relpath`. `locate_listing` hands it
# the root git DISCOVERED from the path; `judge_in_deployment` hands it the root git
# RESOLVED from the environment, with `ledger_is_deployment` set so every record read
# here is that repository's -- and for that caller the root is never ascended from, so
# the name in it is the whole answer and no repository above replaces the one the
# environment selected. The first caller's ascent is what reaches a repository above,
# and arm 3 is where the two are compared. 1 is a refusal, stated;
# 3, for the second caller only, is "no component the caller wrote is this root, or
# what they wrote climbs back out of it", which for that caller is a listing the named
# work tree does not hold and is not this function's to refuse.
name_listing() {
  local path="$1" top="$2" ledger="$3" spelled prefix rest component index
  local prefixes rests shallow deep named_root segment nameable answering walker named
  local subject subrel moved=0 answering_rel='' moved_rel='' physical_name=''
  ledger_is_deployment=0
  [[ "$ledger" != deployment ]] || ledger_is_deployment=1
  # The caller's own components, DEEPEST FIRST, until one of them IS the work
  # tree's root. What is left is the listing's name in the index, and no part of
  # it has been resolved on the filesystem.
  #
  # A RELATIVE PATH IS EXTENDED BY `$PWD` FIRST, and lexically: the components a
  # caller names are the ones they typed PLUS the ones the shell is standing in,
  # and a chain that starts at `.` cannot reach a root above it. Run from inside
  # `findings/` itself, the listing `.` is `findings` in the index and
  # nothing else -- and a chain of `.` alone matches no root, which
  # refused an ordinary by-hand invocation the previous head accepted. `$PWD` is
  # the shell's own spelling of where it is, so this stays the caller's
  # components throughout; the INODE match below is what lets that spelling and
  # the physical root git reports be the same directory.
  #
  # Deepest first rather than shallowest, because the shortest name is the one
  # the index can hold: `../../repo/findings` run from `repo/src`
  # meets the root at `..` on the way down and would be named
  # `../repo/findings`, which is no index entry and which git refuses as
  # a pathspec leaving the work tree -- a false red on a path that is simply
  # spelled the long way round. It also takes the name the checkout shows where a
  # link points back inside the same work tree.
  prefixes=()
  rests=()
  case "$path" in
    /*) spelled="$path" ;;
    .) spelled="${here:-/}" ;;
    *) spelled="$here/$path" ;;
  esac
  if [[ "$spelled" == /* ]]; then
    prefix='/'
    rest="${spelled#/}"
  else
    prefix='.'
    rest="$spelled"
  fi
  while :; do
    prefixes[${#prefixes[@]}]="$prefix"
    rests[${#rests[@]}]="$rest"
    [[ -n "$rest" ]] || break
    component="${rest%%/*}"
    if [[ "$component" == "$rest" ]]; then
      rest=''
    else
      rest="${rest#*/}"
    fi
    case "$prefix" in
      /) prefix="/$component" ;;
      .) prefix="$component" ;;
      *) prefix="$prefix/$component" ;;
    esac
  done
  # RULE 6: THE ROOT IS MATCHED BY INODE AND THE PATH THROUGH IT BY RECORDED MODE, and
  # the second half is the half an inode comparison cannot do. `-ef` FOLLOWS a
  # symlink, so with `loop` a committed symlink to the work tree's own root
  # the prefix `<repo>/loop` IS that root by inode: handed `<repo>/loop/elsewhere`,
  # taking the deepest match named the listing `elsewhere`, answered it out of
  # the root's own `elsewhere/`, and walked straight past the 120000 the index
  # records for `loop`. On a clean checkout of that commit the three tree
  # listings hold no finding under `findings/` and refuse at exit 1; the
  # directory conformed at exit 0.
  #
  # So the root is the SHALLOWEST prefix that is it, and then the caller's
  # components are walked one at a time. A DEEPER prefix may be the root again --
  # `../../repo/findings` spelled from inside `repo/src` comes back
  # to it, and the shortest name is the one the index can hold -- but the walk
  # reaches that re-entry only THROUGH COMPONENTS THE RECORDS CALL DIRECTORIES.
  # A component recorded as anything else, or recorded as nothing at all, stops
  # the walk where it stands: no index entry is named by a path through it, the
  # longer name stays, and recorded_kind_of is what says so.
  #
  # A `.` or a `..` is stepped over rather than asked about. Neither names an
  # index entry, and a segment holding one is not a path git can be asked about
  # at all -- `a/..` is `a`'s parent only when `a` is a directory. They reach
  # here only from the leading `..` of a spelling like `../../repo/src`,
  # which is an ordinary one.
  #
  # AND AN EMPTY NAME IS NOT A LISTING'S NAME, WHICH IS WHERE THE QUESTION MOVES
  # TO ANOTHER REPOSITORY. The name below comes out empty exactly where the
  # listing IS a work tree's own root, and the empty path names THE WHOLE OF
  # THAT REPOSITORY'S INDEX -- every entry it holds, read as this repository's
  # ledger. For an INITIALISED SUBMODULE at `findings` that is what happened:
  # discovery lands in the DEEPEST work tree the path enters, `rev-parse
  # --show-toplevel` from inside `<super>/findings` answers `<super>/findings`,
  # and the submodule's entries were counted as findings while the superproject
  # records the path at mode 160000 -- a GITLINK, which is a recorded type and
  # not a directory to descend into. Measured on a clean checkout -- `git status
  # --porcelain` exit 0 and empty -- of a superproject recording `findings` at
  # 160000 with a finding-shaped file at the submodule's root: the three tree
  # listings refuse at exit 1 `names no finding` and the same checkout's
  # `findings` DIRECTORY conformed at exit 0.
  #
  # Answering from the repository that RECORDS that root is what puts 160000
  # under the rule that already decides the other three: 100644 and 100755 are a
  # file listing, 120000 is neither a listing nor a finding, and 160000 joins
  # them at the same place -- recorded_kind_of sees the gitlink AT the path and
  # reports a blob at mode 160000, or sees it ABOVE the path and reports the path
  # unnameable. Both are what a tree listing of the same commit says for the same
  # path.
  #
  # THE EMPTY NAME IS THE WHOLE OF THE CONDITION, AND THAT IS THE HALF THE FIRST
  # CUT OF THIS GOT WRONG. It ascended out of EVERY submodule, whatever the
  # listing was called inside it, and so threw away the ledger of a project that
  # simply lives in one. Measured with the project itself an initialised
  # submodule at `host/project`, its base holding one finding and its head
  # holding another of the same description -- both checkouts clean -- and the
  # validator run from `project` with its ordinary `findings/`: the merge-base
  # listing plus that directory answered exit 0 `conforms` where the same state
  # through the three generated tree listings answered exit 1 `names 2
  # findings`, and the directory alone answered exit 1 `names no finding` where
  # the project's own ledger holds one. A false green, a false red, and two
  # EQUIVALENT INPUTS disagreeing about one commit. A listing INSIDE a work tree
  # is named by that work tree's index and nothing above it is asked, which is
  # the case an ordinary project is, and it is the case this walk never enters.
  #
  # THE ASCENT REPEATS AND DOES NOT STOP AT THE FIRST REPOSITORY THAT DISCLAIMS A
  # PARENT. An ordinary nested repository inside a submodule is recorded by
  # nothing -- the submodule's index holds no entry for it -- and the gitlink
  # that blocks it is one level further out: with `<super>/findings` a clean
  # 160000 and an ignored repository at `<super>/findings/nested` holding a
  # finding-shaped file at its own root, the listing conformed at exit 0 while
  # the same commit's three tree listings refused at exit 1 `names no finding`.
  # So `walker` is how far out the ascent has got and `answering` is the
  # OUTERMOST work tree whose records NAME THE LISTING ROOT -- never whatever the
  # walk has reached, which is the drift the loop below is written against. A
  # repository nothing above records keeps its own index, exactly as before, and
  # the ascent above it only looks.
  #
  # WHAT IT COSTS, counted with GIT_TRACE on this tree rather than read off the
  # code: nothing at all unless the listing is a work tree's own root, because
  # the name is worked out FIRST and a non-empty one ends this before a single
  # call is made. An ordinary repository's `findings/` directory with no
  # repository above it goes from 4 git invocations to 3 -- the submodule query
  # the previous head made unconditionally is gone -- and the five files
  # .github/workflows/pr-policy.yml builds under RUNNER_TEMP and hands in make
  # the same 27 in a byte-identical sequence, because nothing records them and
  # they return above without reaching here. A listing that IS a submodule's root
  # pays for the ascent: 6 invocations become 14, seven of them `repository_above`
  # walking to `/` to decide that git's silence about a repository above is an
  # absence and not a failure to look. An ordinary repository nested under a
  # gitlink goes from 5 to 18, which is that walk at two levels.
  while :; do
    shallow=-1
    deep=-1
    index=0
    while (( index < ${#prefixes[@]} )); do
      if [[ "${prefixes[index]}" -ef "$top" ]]; then
        if (( shallow < 0 )); then
          shallow=$index
        fi
        deep=$index
      fi
      index=$(( index + 1 ))
    done
    # RULE 6'S ONE DELIBERATE DIFFERENCE, AND IT IS HERE. The written chain names
    # the listing, and this is the point where a caller may have written no name
    # at all: the ascent has moved authority to a work tree ABOVE the listing's
    # own root, the caller's components stop at a root further in -- a component
    # of the path was a link OUT of the written tree -- and no prefix is that new
    # root. Refusing was measured: with `EXT` recording `project/P2_…md`,
    # `EXT/project` its own repository and `W/link -> EXT/project`, `project`
    # spelled from `EXT` conformed at exit 0 while `link` spelled from `W`
    # refused at exit 1. One directory, two spellings, two answers, which is the
    # shape every P1 in this file has been.
    #
    # THE NAME IS TAKEN FROM GIT'S OWN SPELLING, AND ONLY BECAUSE THE CALLER GAVE
    # NONE. `subject` and the root that answers are both `--show-toplevel`
    # answers, so the segment between them is physical and is exactly what
    # `records_path` has just matched. It is NOT the general rule, and the
    # difference is not which case a round was shown: WHERE THE CALLER'S CHAIN
    # DOES REACH THE NEW ROOT their components still decide, because the index
    # records what they wrote and not what the link lands on. Measured, with
    # `EXT` recording `alias` at 120000 pointing at `real` AND `real/P2_…md`
    # underneath, and `EXT/real` a nested repository: `alias` is answered from
    # the caller's name -- mode 120000, not a listing, no finding -- while `real`
    # is a tree and conforms. Both match what a tree listing of that commit gives
    # for the same path, and this arm does not touch either, because the prefix
    # match succeeds for both.
    #
    # A CALLER'S PATH THAT NEVER NAMED ITS OWN LISTING ROOT IS STILL REFUSED, and
    # that is the branch below: the ascent has not moved, the root is the
    # listing's own, and respelling the listing is a remedy the caller can act
    # on. Blaming the caller's spelling for a root THIS WALK chose is not.
    if (( shallow < 0 )); then
      if (( moved )); then
        physical_name="$moved_rel"
        break
      fi
      [[ "$ledger" != deployment ]] || return 3
      echo "branch-name-policy: '$path' is inside the work tree at '$top' and no part" >&2
      echo "  of the path as it was written names that root, so what the index records" >&2
      echo "  for it cannot be worked out. Give the listing as a path that goes through" >&2
      echo "  the repository's own directory. '$branch' was not judged." >&2
      return 1
    fi
    named_root=$shallow
    segment=''
    nameable=1
    index=$(( shallow + 1 ))
    while (( index <= deep )); do
      component="${rests[index - 1]%%/*}"
      if [[ -n "$segment" ]]; then
        segment="$segment/$component"
      else
        segment="$component"
      fi
      case "$component" in
        .|..) nameable=0 ;;
      esac
      if (( nameable )); then
        recorded_tree "$top" "$segment" || break
      fi
      if [[ "${prefixes[index]}" -ef "$top" ]]; then
        named_root=$index
        segment=''
        nameable=1
      fi
      index=$(( index + 1 ))
    done
    # A NAME THAT CLIMBS OUT OF THE ROOT IT WAS MATCHED AT NAMES NOTHING IN IT, and
    # only the second caller is ever handed such a root. Git finds the environment's
    # work tree from the CALLER'S directory, so `../findings` written from inside it
    # matches that root and then leaves it -- the pathspec `git ls-files` refuses as
    # `outside repository`. A root DISCOVERY finds holds the directory it was
    # discovered from, and a component the caller wrote cannot leave it.
    #
    # AND FOR THAT CALLER THE NAME IS THE WHOLE OF THE ANSWER, EMPTY OR NOT: THE
    # REPOSITORY THE ENVIRONMENT SELECTS IS THE ONE THAT IS READ, SO NOTHING BELOW MOVES
    # IT. The ascent below is DISCOVERY's -- discovery lands in the deepest work tree a
    # path enters and must go and find which repository records it -- and a root the
    # environment selected was not found that way. Taken for both callers, it moved an
    # empty name out to whatever repository above recorded the root and cleared
    # `ledger_is_deployment` on the way, so the records `judge_in_deployment` compared
    # were that repository's and the selected index was never opened: exit 0 `conforms`
    # at `e3a91ff3` over a selected index recording a twin, where `231c1aad` refuses --
    # the environment section at the top of this file has the run and its `strace`. The
    # repository above is not lost: it is the PATH's, reached by this same ascent from
    # `locate_listing`, and arm 3 compares what it records with what the selected one
    # records.
    if [[ "$ledger" == deployment ]]; then
      case "/${rests[named_root]}/" in
        */../*) return 3 ;;
      esac
      break
    fi
    # A name the work tree's own index can hold. Only an EMPTY one asks another
    # repository, and only then is anything above this one looked at.
    [[ -z "${rests[named_root]}" ]] || break
    # THE QUESTION IS FIXED AT THE LISTING ROOT AND ONLY THE CANDIDATE ANCESTOR
    # ADVANCES. `subject` is what every candidate is asked about and it never
    # moves; `walker` is only how far out the ascent has got, and asking a
    # candidate about IT mutates the question as the walk rises -- setting out
    # asking who records the listing and ending up asking who records wherever
    # the walk has reached. The false green that drift cost is a fixture: an
    # ancestor recording a SIBLING under the listing's parent answered yes for
    # the listing, so `outer` tracking `project/seed.txt` took authority over an
    # unrecorded repository at `outer/project/nested` and its ledger vanished.
    # A GITLINK ANCESTOR ANSWERS THE SAME EITHER WAY and is not evidence this is
    # right: `records_path` counts an ancestor recorded AT ITS OWN NAME as a
    # blob above the path, so `findings` at 160000 answers yes for
    # `findings/nested` as it did for `findings`. The sibling is the case that
    # separates them, because an ancestor the records hold ENTRIES UNDER is a
    # directory of that ledger's and says nothing about what is nested in it.
    subject="$top"
    answering="$top"
    walker="$top"
    while :; do
      enclosing_work_tree "$walker" "$path" || return 1
      [[ -n "$enclosing_root" ]] || break
      named=0
      # The LISTING ROOT's path within the candidate, and the separator is
      # dropped on its own rather than as part of the prefix: with `/` the root
      # above, `${subject#"/"/}` strips nothing and an ABSOLUTE path would go to
      # `ls-files` as a pathspec leaving the work tree. Every candidate is a
      # proper ancestor of `walker` and `walker` is `subject` or an ancestor of
      # it, so a candidate is always a proper ancestor of `subject` too and this
      # is always a prefix strip.
      subrel="${subject#"$enclosing_root"}"
      records_path "$enclosing_root" "${subrel#/}" || named=$?
      if (( named == 2 )); then
        echo "branch-name-policy: the repository at '$enclosing_root' contains the work" >&2
        echo "  tree at '$walker' and its index could not be read, so whether it records" >&2
        echo "  '$path' is not known. That is refused rather than answered out of the" >&2
        echo "  nearest index below it, which is what a successful empty answer to the" >&2
        echo "  same question was read as. '$branch' was not judged." >&2
        if [[ -n "$probe_stderr" ]]; then
          indent "$probe_stderr"
        fi
        return 1
      fi
      if (( named == 0 )); then
        answering="$enclosing_root"
        answering_rel="${subrel#/}"
      fi
      walker="$enclosing_root"
    done
    # Nothing above records this root, so its own index is the answer and the
    # name stays the empty one. Every ascent that does move goes strictly
    # UPWARDS, which is what bounds this.
    [[ "$answering" != "$top" ]] || break
    top="$answering"
    moved_rel="$answering_rel"
    moved=1
  done
  listing_world=records
  listing_toplevel="$top"
  if [[ -n "$physical_name" ]]; then
    listing_relpath="$physical_name"
  else
    listing_relpath="${rests[named_root]}"
  fi
  return 0
}

# WHAT GIT RECORDS FOR THE LISTING, and nothing about what the checkout holds:
# `recorded_kind_of <work-tree root> <path within it>`, read through `ledger_probe`
# so the one function answers for the repository the path reaches and for the one
# the environment names alike.
#
#   tree        it records entries UNDER the path. `recorded_children` holds the
#               immediate ones, `<mode><TAB><name>` per line.
#   blob        it records the path ITSELF, at `recorded_mode`.
#   unnameable  a component ABOVE the path is a blob, so no index entry and no
#               tree entry can be named by this path at all.
#   absent      it records nothing at it, under it, or above it.
#
# `:(literal)` because a pathname is the CALLER'S to choose and a pathspec is
# not a pathname: a listing at `:weird` is read by git as pathspec magic, and
# plain `-- ':weird'` matched nothing at all where the literal form matches the
# path -- a listing silently read as recording nothing, which is the narrowing
# every rule here refuses.
#
# `-z` so a name is never quoted or escaped, and the records are READ as
# NUL-delimited records rather than CONVERTED to lines. A newline is legal in a
# filename and NUL is the one byte that is not, so turning the separator into a
# newline is what let `noise<LF>P2_<category>_<ts>_<desc>.md` arrive as two
# records: the second carried no mode and no tab, the real finding of that name
# was dropped, and the name it should have made ambiguous conformed at exit 0
# while the tree listings refused it at exit 1. A name holding a newline is
# dropped here rather than split, and nothing is lost by it: no such name can
# match P<n>_<category>_<timestamp>_<description>.md, so it is no finding and
# cannot make another name ambiguous. `git ls-tree` C-QUOTES the same name in
# the tree listings, where the quoted form matches no finding either.
#
# `ls-files` is enumerated as answering 0 AND NOTHING ELSE, because by here git
# has already said this path is inside a work tree: a 128 after that is an index
# it could not read, never an absence, and the two were one answer while the
# status was discarded.
#
# THE ANCESTORS ARE ASKED ABOUT ONLY WHERE THE PATH ITSELF RECORDS NOTHING, and
# deepest first, so the query that answers is the narrowest one that can. The
# first ancestor git records anything for settles it: a record wearing that
# ancestor's exact name is a blob, and the path is unnameable; anything else
# means the ancestor is a directory in the ledger and the path below it is
# simply untracked.
#
# AND THAT WALK IS OVER AN INDEX PATH TOO, shortened with `${anc%/*}` rather than
# through `path_parent` for the reason stated in that function's header: this
# climbs `listing_relpath`, which is built by splitting on `/` alone, and the
# native rule would answer `c:/` where the index records `c:`.
recorded_kind=''
recorded_mode=''
recorded_children=''
unnameable_component=''
recorded_kind_of() {
  local top="$1" rel="$2" record name rest anc
  recorded_kind=''
  recorded_mode=''
  recorded_children=''
  unnameable_component=''
  if [[ -z "$rel" ]]; then
    ledger_probe '0' -- -C "$top" ls-files -sz
  else
    ledger_probe '0' -- -C "$top" ls-files -sz -- ":(literal)$rel"
  fi
  if (( ${#probe_records[@]} > 0 )); then
    for record in "${probe_records[@]}"; do
      name="${record#*$'\t'}"
      if [[ -n "$rel" && "$name" == "$rel" ]]; then
        recorded_kind=blob
        recorded_mode="${record%% *}"
        return 0
      fi
    done
    recorded_kind=tree
    for record in "${probe_records[@]}"; do
      name="${record#*$'\t'}"
      if [[ -n "$rel" ]]; then
        case "$name" in
          "$rel"/*) rest="${name#"$rel"/}" ;;
          *) continue ;;
        esac
      else
        rest="$name"
      fi
      # An entry below a subdirectory is `sub/name` and is in no listing here:
      # the subdirectory is not a finding whatever it holds, and what it holds is
      # not this directory's.
      case "$rest" in
        */*) continue ;;
        *$'\n'*) continue ;;
      esac
      recorded_children="$recorded_children${record%% *}"$'\t'"$rest"$'\n'
    done
    return 0
  fi
  anc="$rel"
  while [[ "$anc" == */* ]]; do
    anc="${anc%/*}"
    ledger_probe '0' -- -C "$top" ls-files -sz -- ":(literal)$anc"
    if (( ${#probe_records[@]} > 0 )); then
      for record in "${probe_records[@]}"; do
        name="${record#*$'\t'}"
        if [[ "$name" == "$anc" ]]; then
          recorded_kind=unnameable
          recorded_mode="${record%% *}"
          unnameable_component="$anc"
          return 0
        fi
      done
      recorded_kind=absent
      return 0
    fi
  done
  recorded_kind=absent
  return 0
}

# The candidate names, one per line and in the order they were read. `sort -u`
# used to collect them and is an external command; the dedup it did is done at
# the match instead of here, because a membership test per name is quadratic in
# the size of the ledger -- 285 findings in three listings is 855 tests against a
# string that grows to 20 KB -- and what the rule needs is only that a filename
# in more than one listing counts ONCE, which is a property of the handful of
# names that MATCH. Order is kept so an ambiguity is reported in the order the
# listings were given.
candidate_lines=$'\n'
add_candidate() {
  candidate_lines="$candidate_lines$1"$'\n'
}

# The findings in `recorded_children`, which is `<mode><TAB><name>` per line.
#
# Two sets rather than a lookup per name: bash 3.2 has no associative array and
# this file runs wherever the suite is run by hand. A name is wrapped in newlines
# on both sides, so a membership test is exact and not a prefix -- WHICH HOLDS
# ONLY BECAUSE NO NAME IN EITHER SET CARRIES A NEWLINE. A CONFLICTED entry is
# recorded at SEVERAL stages: an ordinary content conflict is a regular blob at
# every stage and stays a finding, while a regular file conflicting with a
# symlink is recorded at both kinds, lands in both sets, and is not a finding --
# the non-regular set is tested first.
add_recorded_candidates() {
  local record mode name regular other
  regular=$'\n'
  other=$'\n'
  while IFS= read -r record; do
    [[ -n "$record" ]] || continue
    mode="${record%%$'\t'*}"
    name="${record#*$'\t'}"
    case "$mode" in
      100644|100755) regular="$regular$name"$'\n' ;;
      *) other="$other$name"$'\n' ;;
    esac
  done <<< "$recorded_children"
  while IFS= read -r record; do
    [[ -n "$record" ]] || continue
    name="${record#*$'\t'}"
    case "$other" in
      *$'\n'"$name"$'\n'*) continue ;;
    esac
    case "$regular" in
      *$'\n'"$name"$'\n'*) add_candidate "$name" ;;
    esac
  done <<< "$recorded_children"
}

# judge_in_deployment <listing>: the four arms the environment section at the top of
# this file states, for a listing whose own repository -- or the absence of one --
# `locate_listing` has already found. 1 is a refusal, and says which arm refused. 0
# hands the listing back to `read_listing` either as it was found, or ANSWERED: with
# `listing_classified` set, the records that decide it are already read, and they
# are the repository the environment names wherever the path reaches none.
#
# ARM 3 COMPARES WHAT IS RECORDED, NOT WHICH REPOSITORY RECORDS IT, because the two
# can be one repository reached two ways -- `GIT_DIR` naming the very `.git`
# discovery finds -- or two with one answer, and either way the listing has one
# ledger. Kind, mode and children are the whole of what `read_listing` decides from,
# so equal ones decide identically; what is refused is two DIFFERENT answers for one
# directory, and neither is chosen. When they are equal the path's own reading is
# what is kept, so the run's words are the words the run with nothing exported says.
listing_classified=0
judge_in_deployment() {
  local listing="$1" world="$listing_world" top="$listing_toplevel" rel="$listing_relpath"
  local placed=0 kind mode children said_kind
  if (( ! deployment_resolved )); then
    echo "branch-name-policy: git could not resolve a repository from '$PWD' with the names" >&2
    echo "  this environment exported, so '$listing' has no repository to be judged in, and" >&2
    echo "  the environment names one: $environment_ledger." >&2
    echo "  A listing is judged in the repository those names select or not at all. Correct" >&2
    echo "  them, or clear them to judge by the path alone. '$branch' was not judged." >&2
    if [[ -n "$deployment_said" ]]; then
      indent "$deployment_said"
    fi
    return 1
  fi
  name_listing "$listing" "$deployment_top" deployment || placed=$?
  if (( placed == 1 )); then
    ledger_is_deployment=0
    return 1
  fi
  if (( placed == 3 )); then
    ledger_is_deployment=0
    listing_world="$world" listing_toplevel="$top" listing_relpath="$rel"
    # A git directory exported WITHOUT a work tree is rooted wherever git is asked
    # from, so "outside it" says where the caller stands and not where the listing
    # is: a regular file git records at 120000 from its own directory is outside the
    # caller's, and its target text would be read as names. The exception is not made.
    if [[ "$world" == filesystem ]] && [[ -L "$listing" || -f "$listing" ]]; then
      (( environment_git_dir_named && ! environment_work_tree_named )) || return 0
    fi
    echo "branch-name-policy: '$listing' is not inside '$deployment_top', the work tree git" >&2
    echo "  resolves from '$PWD' with the names this environment exported, and" >&2
    echo "  the environment names one: $environment_ledger." >&2
    echo "  A listing is judged in the repository those names select or not at all, so this" >&2
    echo "  is refused rather than answered by another. Clear them to judge by the path alone," >&2
    echo "  or export GIT_WORK_TREE with GIT_DIR so the work tree is not wherever git is run." >&2
    return 1
  fi
  recorded_kind_of "$listing_toplevel" "$listing_relpath"
  ledger_is_deployment=0
  if [[ "$world" == records ]]; then
    kind="$recorded_kind" mode="$recorded_mode" children="$recorded_children"
    listing_world="$world" listing_toplevel="$top" listing_relpath="$rel"
    recorded_kind_of "$top" "$rel"
    if [[ "$kind" != "$recorded_kind" || "$mode" != "$recorded_mode" || "$children" != "$recorded_children" ]]; then
      said_kind="$kind${mode:+ at mode $mode}"
      [[ "$kind" != "$recorded_kind" || "$mode" != "$recorded_mode" ]] || said_kind="$said_kind with other entries"
      echo "branch-name-policy: the repository whose work tree is '$top' records '$listing' as" >&2
      echo "  $recorded_kind${recorded_mode:+ at mode $recorded_mode}, and the one git resolves from '$PWD' with the" >&2
      echo "  names this environment exported records it as $said_kind, and" >&2
      echo "  the environment names one: $environment_ledger." >&2
      echo "  Two ledgers answering differently for one directory is refused rather than" >&2
      echo "  settled by either of them." >&2
      return 1
    fi
    listing_classified=1
    return 0
  fi
  if (( ! environment_git_dir_named || ! environment_work_tree_named )); then
    echo "branch-name-policy: no repository the path reaches records '$listing', and" >&2
    echo "  the environment names one: $environment_ledger." >&2
    echo "  Its records answer for such a listing only where GIT_DIR and GIT_WORK_TREE are" >&2
    echo "  both exported: a git directory alone takes whatever directory git is asked from" >&2
    echo "  as its work tree's root, and a work tree alone takes its repository from wherever" >&2
    echo "  git is run. Export both, or clear them to judge by the path alone." >&2
    return 1
  fi
  listing_world=records
  listing_classified=1
  return 0
}

# read_listing <listing>: add every finding filename in one listing to the
# candidate set. A read that FAILS returns non-zero and never an empty set.
#
# THE RECORDS DECIDE WHEREVER THERE ARE ANY, and the filesystem is not consulted
# at all in that case -- not for which names are there, not for what each name
# is, and not for whether the path is a directory. That is what makes this answer
# the same question `git ls-tree` answers for the same commit: a committed
# symlink named like a finding is a `120000 blob` here and there; a sparse
# checkout's excluded finding is an index entry here and a tree entry there; a
# `findings` the checkout replaced with a link is still the directory the
# index records; and a materialised link's BYTES are never read as a listing,
# whatever the checkout put in its place.
read_listing() {
  local listing="$1" out='' entry record mode name read_status=0 is_file=0
  listing_classified=0
  locate_listing "$listing" || return 1
  # WHERE THE ENVIRONMENT NAMES A REPOSITORY, THE LISTING IS JUDGED IN IT OR NOT AT
  # ALL, by the four arms the environment section at the top of this file states.
  # Nothing below knows which repository's records it is reading, and needs not to.
  if [[ -n "$environment_ledger" ]]; then
    judge_in_deployment "$listing" || return 1
  fi
  if [[ "$listing_world" == records ]]; then
    (( listing_classified )) || recorded_kind_of "$listing_toplevel" "$listing_relpath"
    case "$recorded_kind" in
      tree)
        add_recorded_candidates
        return 0
        ;;
      blob)
        case "$recorded_mode" in
          100644|100755)
            # A tracked regular file is a FILE LISTING: a list of names a caller
            # wrote, which is a different input from the ledger's directory and
            # is read as one wherever it lives. What is read is a real regular
            # file and never a link standing in for one, because a link's target
            # text read as a listing is how a finding nobody filed was invented.
            if [[ -L "$listing" || ! -f "$listing" ]]; then
              echo "branch-name-policy: git records '$listing' as a regular file and the" >&2
              echo "  checkout does not hold one there, so the names in it are not known." >&2
              echo "  That is refused rather than read from whatever the checkout put in its" >&2
              echo "  place." >&2
              return 1
            fi
            is_file=1
            ;;
          *)
            echo "branch-name-policy: git records '$listing' as mode $recorded_mode, which is" >&2
            echo "  neither a regular file nor a directory: it is not a findings listing," >&2
            echo "  and it holds no finding. A tree listing of the same commit holds none" >&2
            echo "  for it either." >&2
            return 0
            ;;
        esac
        ;;
      unnameable)
        echo "branch-name-policy: git records '$unnameable_component' as mode $recorded_mode, so" >&2
        echo "  no index entry and no tree entry is named by '$listing': what is at the" >&2
        echo "  end of it is recorded somewhere else and is not this path's ledger. It" >&2
        echo "  holds no finding, which is what a tree listing of the same commit gives" >&2
        echo "  for it too." >&2
        return 0
        ;;
      *)
        # Git records nothing at this path, under it or above it -- it is
        # untracked, and inside a work tree UNTRACKED NAMES ARE NOT THE LEDGER.
        # A directory of untracked files is the empty set here, which is what a
        # tree listing of the same commit gives for it: counting them is the
        # disagreement this whole rule exists to close, and it ran the expensive
        # way round -- an untracked twin beside a committed finding was exit 1
        # `names 2 findings` through the directory and exit 0 `conforms` through
        # the trees.
        #
        # A REGULAR FILE IS STILL READ, because a file listing is a different
        # input: a list of names the caller wrote, which the workflow builds in
        # RUNNER_TEMP and a maintainer may build anywhere, tracked or not. It is
        # the ledger's DIRECTORY that the records answer for.
        if [[ -L "$listing" ]]; then
          echo "branch-name-policy: findings listing '$listing' is a symlink, so it is" >&2
          echo "  not a findings directory and holds no finding. A tree listing of the" >&2
          echo "  same commit holds none for it either." >&2
          return 0
        fi
        if [[ -f "$listing" ]]; then
          is_file=1
        elif [[ -d "$listing" ]]; then
          echo "branch-name-policy: git records nothing at '$listing', under it or above" >&2
          echo "  it, so the ledger holds no finding there whatever the checkout does." >&2
          echo "  An untracked file is not a filed finding: a tree listing of the same" >&2
          echo "  commit holds none for this path either. Commit the finding to file it." >&2
          return 0
        else
          echo "branch-name-policy: findings listing '$listing' is neither a file nor a directory" >&2
          return 1
        fi
        ;;
    esac
  fi
  # A listing with no repository over it: the filesystem is the whole of the
  # evidence, and a symlink is still not a findings directory.
  if (( ! is_file )) && [[ "$listing_world" != records ]] && [[ -L "$listing" ]]; then
    echo "branch-name-policy: findings listing '$listing' is a symlink, so it is" >&2
    echo "  not a findings directory and holds no finding of its own." >&2
    return 0
  fi
  if (( ! is_file )) && [[ -d "$listing" ]]; then
    list_dir "$listing" || {
      echo "branch-name-policy: findings listing '$listing' is a directory whose entries" >&2
      echo "  could not be listed, so the names in it are not known. That is refused" >&2
      echo "  rather than read as a directory with nothing in it." >&2
      if [[ -n "$capture_error" ]]; then
        indent "$capture_error"
      fi
      return 1
    }
    if (( ${#dir_entries[@]} > 0 )); then
      for entry in "${dir_entries[@]}"; do
        # A NAME THAT CANNOT BE HELD ON A LINE IS NOT A FINDING, AND IS SAID SO
        # RATHER THAN SPLIT. The set this resolves against is a set of lines, and
        # a finding's name is P<n>_<category>_<timestamp>_<description>.md, which
        # no newline fits any part of. A CARRIAGE RETURN is different and is left
        # alone -- a directory entry has no line endings, so a carriage return
        # there is part of the name.
        case "$entry" in
          *$'\n'*)
            echo "branch-name-policy: a name in '$listing' holds a newline, so it is" >&2
            echo "  no finding's name and is not in the candidate set:" >&2
            printf '  %q\n' "$entry" >&2
            continue
            ;;
        esac
        # A SYMLINK IS NOT A FINDING, and it is tested FIRST because -e and -f
        # both follow one: a link named like a finding and pointing at any
        # regular file resolved a fix-P*/ branch here while git's mode filter
        # refused the identical commit. Testing -L first also keeps a DANGLING
        # link a non-finding rather than a read failure, which is what git says
        # about it too.
        if [[ -L "$listing/$entry" ]]; then
          continue
        fi
        # An entry the listing named and this cannot stat is a READ FAILURE and
        # not a non-finding: a directory can be readable and still not
        # searchable, and every name in it would otherwise be dropped in silence.
        if [[ ! -e "$listing/$entry" ]]; then
          echo "branch-name-policy: '$listing/$entry' is listed and cannot be examined" >&2
          return 1
        fi
        [[ -f "$listing/$entry" ]] || continue
        add_candidate "$entry"
      done
    fi
    return 0
  fi
  if (( is_file )) || [[ -f "$listing" ]]; then
    # THE FILE IS READ ONCE, AND WHAT IS CHECKED IS WHAT IS PARSED -- read_file
    # opens the caller's path exactly once and everything below parses the
    # private copy it made. Measured on this listing: the NUL check counted the
    # file twice and `cat` read it a third time, a replacement landed in the
    # window between the counts and the read -- atomically, by rename -- and the
    # ambiguous name conformed at exit 0 where the unreplaced file refuses it at
    # exit 1.
    read_file "$listing" || read_status=$?
    if (( read_status == 2 )); then
      echo "branch-name-policy: findings listing '$listing' could not be opened" >&2
      return 1
    fi
    # A NUL IS NOT A SEPARATOR AND NOT PART OF A NAME, so a listing holding one
    # is a caller who wrote records where lines were asked for. read_file says so
    # with a status, which is what stops a caller reading past it.
    if (( read_status == 3 )); then
      echo "branch-name-policy: findings listing '$listing' holds a NUL byte, which" >&2
      echo "  no filename can contain and no line ending is, so its records cannot be" >&2
      echo "  read as names. Write it with LF or CRLF line endings, one finding" >&2
      echo "  filename per line." >&2
      return 1
    fi
    if (( read_status != 0 )); then
      echo "branch-name-policy: findings listing '$listing' could not be read to the" >&2
      echo "  end, so the names in it are not known. That is refused rather than read" >&2
      echo "  as a listing with nothing in it: a narrowed candidate set turns an" >&2
      echo "  ambiguous name into an accepted one." >&2
      if [[ -n "$file_error" ]]; then
        indent "$file_error"
      fi
      return 1
    fi
    out="$file_bytes"
    # CRLF IS A LINE ENDING HERE AND NEVER PART OF A NAME. A listing written on
    # Windows leaves a carriage return on the end of every name, none of them
    # matches a finding, and the set NARROWS IN SILENCE -- which is precisely
    # how an ambiguous name becomes an accepted one. Measured on two listings
    # naming one description: exit 1 `names 2 findings` with LF throughout, exit
    # 0 `conforms` with the second listing converted to CRLF.
    out="${out//$'\r\n'/$'\n'}"
    out="${out%$'\n'}"
    # A carriage return that is NOT a line ending is neither a line ending nor
    # part of a name this could match, and guessing which would narrow the set
    # again. A listing this cannot read is a refusal.
    if [[ "$out" == *$'\r'* ]]; then
      echo "branch-name-policy: findings listing '$listing' holds a carriage return" >&2
      echo "  that is not a CRLF line ending, so its names cannot be read. Write it" >&2
      echo "  with LF or CRLF line endings, one finding filename per line." >&2
      return 1
    fi
    # The whole listing at once rather than a call per name: its records are
    # already one name per line, a blank line is a name no finding has, and a
    # loop over 285 names costs ten times what this does.
    candidate_lines="$candidate_lines$out"$'\n'
    return 0
  fi
  echo "branch-name-policy: findings listing '$listing' is neither a file nor a directory" >&2
  return 1
}


# ---- what the pull request DID, as two listings a caller built ------------------------------
#
# listing_text <path> <what>: the text of one of those listings, in `listing_bytes`, with CRLF taken
# as a line ending and the trailing newline removed. Non-zero, with the reason on stderr, for
# anything that could not be read WHOLE.
#
# This is the finding listings' file branch, held to the same four rules and for the same reasons,
# which are argued where read_file is: an unopenable listing and an unreadable one are not an empty
# listing; a NUL is a caller who wrote records where lines were asked for; and CRLF is a line ending
# and never part of a path, because a listing written on Windows otherwise leaves a carriage return
# on every line and every one of them stops matching -- which for THESE listings would drop a path
# outside findings/ out of the set, and dropping one is an acceptance.
listing_bytes=''
listing_text() {
  local path="$1" what="$2" status=0
  listing_bytes=''
  read_file "$path" || status=$?
  case "$status" in
    0) ;;
    2)
      echo "branch-name-policy: the $what listing '$path' could not be opened" >&2
      return 1
      ;;
    3)
      echo "branch-name-policy: the $what listing '$path' holds a NUL byte, which no path can" >&2
      echo "  contain and no line ending is, so its records cannot be read as paths." >&2
      return 1
      ;;
    *)
      echo "branch-name-policy: the $what listing '$path' could not be read to the end, so what" >&2
      echo "  this pull request changed is not known. That is refused rather than read as a pull" >&2
      echo "  request that changed nothing." >&2
      if [[ -n "$file_error" ]]; then
        indent "$file_error"
      fi
      return 1
      ;;
  esac
  listing_bytes="${file_bytes//$'\r\n'/$'\n'}"
  listing_bytes="${listing_bytes%$'\n'}"
  if [[ "$listing_bytes" == *$'\r'* ]]; then
    echo "branch-name-policy: the $what listing '$path' holds a carriage return that is not a" >&2
    echo "  CRLF line ending, so its paths cannot be read. Write it with LF or CRLF line" >&2
    echo "  endings, one record per line." >&2
    return 1
  fi
  return 0
}

# check_added_findings <listing text>: every file the pull request adds or renames under
# findings/ is a finding -- P0_ to P3_ in the name, P0 to P3 in the frontmatter -- except the
# directory's own README.md and PROCESS.md, by exact path.
#
# EITHER LEDGER PREFIX. The ledger moved from reviews/findings/ to findings/ on 2026-09-12 (pull
# request #276) and pr-policy.yml hands this the PULL REQUEST'S OWN head SHA, so a head cut before
# the move files under the old prefix and changed-in-range.sh now names both. It named only
# findings/ until the same change, which on such a head produced an EMPTY listing and so ran this
# rule over nothing: measured on one repository laid out both ways, a branch filing a non-finding
# and an out-of-range severity was exit 1 under findings/ and exit 0, `conforms`, under
# reviews/findings/. Accepting the old prefix here is what keeps that repair from becoming a false
# RED instead -- with the listing widened and this contract left alone, a clean pre-move pull
# request filing one valid finding was refused for naming `a path outside findings/`. A path under
# the old prefix at a POST-move head is refused elsewhere, by C5 of test-docs-consistency.sh, which
# fails on any tracked path there; this rule judges what a file IS, not where the ledger has got to.
#
# EVERY BAD FILE IS NAMED, not the first one: a refusal that stops at one turns a fix into a queue
# of pushes. A record this cannot read at all is a different thing and refuses at once, because a
# listing half of which is unreadable is a set that has silently narrowed, and a narrowed set here
# is a file that goes unchecked.
check_added_findings() {
  local text="$1" line sev path name bad=''
  while IFS= read -r line; do
    [[ -n "$line" ]] || continue
    [[ "$line" == *$'\t'* ]] \
      || fail "the added-findings listing holds a record with no tab in it, so its severity and
  its path cannot be told apart. Each record is <severity><TAB><path>:
    $line"
    sev="${line%%$'\t'*}"
    path="${line#*$'\t'}"
    # The listing's own contract, checked rather than assumed. A record naming a path somewhere
    # else is a listing built wrongly, and judging finding names by it would refuse files that are
    # not findings at all.
    case "$path" in
      findings/?*|reviews/findings/?*) ;;
      *) fail "the added-findings listing names a path outside the finding ledger, which is not
  what it carries. It holds the files this pull request adds or renames under findings/, or under
  reviews/findings/ where its head predates the move:
    $path" ;;
    esac
    # THE DIRECTORY'S OWN TWO DOCUMENTS ARE NOT FINDINGS. README.md names and shapes the
    # findings and PROCESS.md is the working process; both sit directly under findings/, and
    # a move of the whole directory adds or renames both. Exact path, exact case: a lower-case
    # readme, another extension, or the same name one directory down is still refused.
    # finding_file_count in scripts/pr-ready-audit.sh skips these same four paths when it counts
    # the files filing an id, and the two lists must agree.
    case "$path" in
      findings/README.md|findings/PROCESS.md) continue ;;
      reviews/findings/README.md|reviews/findings/PROCESS.md) continue ;;
    esac
    name="${path##*/}"
    case "$name" in
      P[0-3]_*) ;;
      *)
        # ONE APPEND PER LINE, because a double-quoted string that spans lines and is followed by
        # anything other than a separator defeats the shape scan in test-pr-policy.sh: it reads the
        # `$'...'` after the closing quote as a command in command position. The scan is a text
        # scan, so what it can read is a constraint on what may be written here.
        bad="$bad  $path"$'\n'
        bad="$bad      its name does not start P0_, P1_, P2_ or P3_"$'\n'
        continue
        ;;
    esac
    case "$sev" in
      P[0-3]) ;;
      *)
        bad="$bad  $path"$'\n'
        bad="$bad      its frontmatter severity is [$sev]"$'\n'
        ;;
    esac
  done <<< "$text"
  [[ -z "$bad" ]] || fail "this pull request files something under findings/ that is not a
  finding. A finding is P<n>_<category>_<timestamp>_<description>.md with a matching frontmatter
  severity, for n in 0..3 (findings/README.md); findings/README.md and findings/PROCESS.md, the
  directory's own documents, are exempt by exact path. A file whose frontmatter carries no
  severity: line at all is reported as [-]. Only the files this pull request ADDS or RENAMES are
  checked, so a name already on master never turns another pull request red:
${bad%$'\n'}"
}

# check_findings_confined <listing text>: a findings/ branch changes the finding ledger and nothing
# else -- findings/, or reviews/findings/ where the head predates the 2026-09-12 move, for the
# reason check_added_findings gives above. Measured before that was added: a findings/<slug> branch
# filing one valid finding on a pre-move head was refused, `changes paths outside findings/`.
#
# AN EMPTY LISTING IS A REFUSAL HERE. Everything else in this file treats "no records" as a set with
# nothing in it, which is the right answer for a ledger that holds no finding; a pull request that
# changes NO PATH AT ALL is not a pull request that files or curates a finding, and accepting it
# would make "the listing was empty" a way through -- which is what every false acceptance this file
# has given looked like from the outside.
check_findings_confined() {
  local text="$1" line outside=''
  [[ -n "$text" ]] || fail "'$branch' changes no path at all, so there is nothing here to file or
  curate. A findings/ branch carries work under findings/; a pull request that changes
  nothing is refused rather than accepted on an empty list of changed paths."
  while IFS= read -r line; do
    [[ -n "$line" ]] || continue
    case "$line" in
      findings/?*|reviews/findings/?*) continue ;;
    esac
    outside="$outside  $line"$'\n'
  done <<< "$text"
  [[ -z "$outside" ]] || fail "'$branch' changes paths outside findings/:
${outside%$'\n'}
  A findings/ branch files or curates findings and repairs no code, which is why it is reviewed at
  the lowest effort there is. Work that touches anything else belongs on the prefix that names it:
  a repair on fix-P<n>/ or bulk-fix-P<n>/, and everything else on feature/, refactor/, docs/,
  standards/, ci/ or gate/. A path git C-quotes -- one holding a control character or a byte
  outside ASCII -- does not begin findings/ and is reported here; a finding's name is
  ASCII throughout."
}

# collect_candidates: the merge base, the head and the pull request's own
# commits taken as one set. A filename in more than one of them is one finding
# and not several, which is every fix-P*/ pull request that has not touched
# findings/ yet.
#
# Each listing is read in THIS shell and appends to the set, so a failure on one
# is a failure here: read through a pipeline it would have been a subshell's, and
# the last listing's status would have stood for all three.
#
# EACH LISTING IS LOCATED AND READ EXACTLY ONCE, AND FOR EVERY BRANCH. A separate
# early check used to look at the listings with the filesystem before this ran,
# which located each one twice -- twelve extra `git` invocations on the three
# listings the workflow passes -- and it could not see a listing that is right:
# a sparse checkout records findings under a path the checkout does not hold, so
# a filesystem existence test on it is a false red on the listing that is most
# certainly correct. So a caller's mistake is reported by the read itself, which
# is the only thing that can tell a missing listing from a recorded one. Reading
# them for a branch that needs no resolution costs one pass and catches a bad
# listing whatever the prefix is.
collect_candidates() {
  if [[ -n "$merge_base_findings" ]]; then read_listing "$merge_base_findings" || return 1; fi
  if [[ -n "$head_findings" ]]; then read_listing "$head_findings" || return 1; fi
  if [[ -n "$range_findings" ]]; then read_listing "$range_findings" || return 1; fi
  return 0
}

if [[ -n "$merge_base_findings$head_findings$range_findings" ]]; then
  # Git is asked once which repository the environment names, before any listing is
  # judged in it; the two diff listings below are no ledger and never ask.
  if [[ -n "$environment_ledger" ]]; then
    resolve_deployment
  fi
  collect_candidates \
    || fail "'$branch' could not be checked: a findings listing could not be read.
  The error is above. A gate that cannot see its input refuses rather than
  deciding it saw nothing, because a narrowed set turns an ambiguous name into
  an accepted one."
fi

# BOTH DIFF LISTINGS ARE READ FOR EVERY BRANCH AND READ EXACTLY ONCE, for the reason the three
# finding listings are: reading a listing the prefix does not need costs one pass and catches a
# caller's mistake whatever the prefix is, and a path is not a value -- re-opening one is a second
# chance for it to hold different bytes. A read that failed refuses here and never reaches the
# rules below with a listing that has quietly narrowed.
changed_paths_text=''
added_findings_text=''
if [[ -n "$changed_paths" ]]; then
  listing_text "$changed_paths" changed-paths \
    || fail "'$branch' could not be checked: the changed-paths listing could not be read.
  The error is above. What this pull request changed is what decides whether its prefix is
  telling the truth, so a listing that cannot be read is a refusal and never a pull request
  that changed nothing."
  changed_paths_text="$listing_bytes"
fi
if [[ -n "$added_findings" ]]; then
  listing_text "$added_findings" added-findings \
    || fail "'$branch' could not be checked: the added-findings listing could not be read.
  The error is above. A listing read in part is a file this pull request files and nothing
  checks, so it is refused rather than read as a pull request that files nothing."
  added_findings_text="$listing_bytes"
fi

# resolve_finding <severity-digit> <category> <description>: the branch claims
# to repair one filed finding. Exactly one filename in that set must carry the
# severity, category and description; the timestamp between them is free.
#
# The match is bash's own, not `grep`'s, which is an external command. The
# pattern is built out of a digit, a category from `category_re` and a
# description already matched against `slug_re`, so every byte of it is
# `[a-z0-9-]` or a digit and none of it can be a metacharacter the caller chose.
resolve_finding() {
  local n="$1" cat="$2" desc="$3" re line seen count=0 matches=''
  [[ -n "$merge_base_findings$head_findings$range_findings" ]] || return 0
  # The set was built above, and a failure to build it refused there. Folding
  # that into the match below would put a read error and an ordinary no-match on
  # the same footing.
  re="^P${n}_${cat}_[0-9]+_${desc}\.md\$"
  # One filename in two listings is ONE finding: the same name matching twice is
  # counted once, which is every fix-P*/ pull request that has not touched
  # findings/ yet. A name matching two DISTINCT findings is ambiguous and
  # is refused, which is the whole point of counting.
  seen=$'\n'
  while IFS= read -r line; do
    [[ -n "$line" ]] || continue
    [[ "$line" =~ $re ]] || continue
    case "$seen" in
      *$'\n'"$line"$'\n'*) continue ;;
    esac
    seen="$seen$line"$'\n'
    count=$(( count + 1 ))
    matches="$matches  $line"$'\n'
  done <<< "$candidate_lines"
  case "$count" in
    1) return 0 ;;
    0) fail "'$branch' names no finding anywhere in this pull request:
  expected exactly one P${n}_${cat}_<timestamp>_${desc}.md, as a regular file
  A fix-P*/ branch repairs one filed finding and mirrors its severity, category
  and description. If this bug was never filed, file it in this pull request:
  every commit of it is read, so filing it in one commit and repairing it in the
  next resolves the name even though the repair deletes the file again." ;;
    *) fail "'$branch' names $count findings, which is ambiguous:
${matches%$'\n'}" ;;
  esac
}

rest="${branch#*/}"
[[ "$rest" != "$branch" ]] || fail "'$branch' has no prefix; it must be <prefix>/<name>"

case "$branch" in
  fix-P[0-3]/*)
    n="${branch#fix-P}"; n="${n%%/*}"
    [[ "$rest" =~ ^${category_re}_${slug_re}$ ]] \
      || fail "'$branch' is not <category>_<description> after the prefix"
    cat="${rest%%_*}"
    desc="${rest#*_}"
    resolve_finding "$n" "$cat" "$desc"
    ;;
  bulk-fix-P[23]/*)
    [[ "$rest" =~ ^${slug_re}$ ]] \
      || fail "'$branch' must be lower-case words joined by single hyphens after the prefix"
    ;;
  bulk-fix-P[01]/*)
    fail "'$branch' batches a severity that is never batched: a P0 or P1 finding
  is repaired on its own fix-P<n>/<category>_<description> branch."
    ;;
  fix/*)
    # A retired prefix says so. It was in the vocabulary until the finding was
    # allowed to be filed by the pull request that repairs it, and a bare "not a
    # known prefix" would send its author looking for a typo.
    fail "'fix/' was retired from the vocabulary: a repair names the finding it
  closes. File the finding under findings/ if it is not filed already,
  and branch fix-P<n>/<category>_<description> after it. The finding is looked
  for at the merge base, at the head AND in this pull request's own commits, so
  filing and repairing it in one pull request works.
  A pull request that only files or curates findings is findings/<slug>."
    ;;
  feature/*|refactor/*|docs/*|standards/*|ci/*|gate/*|findings/*)
    [[ "$rest" =~ ^${slug_re}$ ]] \
      || fail "'$branch' must be lower-case words joined by single hyphens after the prefix"
    ;;
  *)
    fail "'${branch%%/*}/' is not a known branch prefix"
    ;;
esac

# THE NAME IS JUDGED ABOVE AND THE DIFF BELOW, and they are kept apart deliberately: everything
# above this line is a question about the branch's NAME, which is what this file was written to
# answer, and the two rules below are the only questions it asks about what the pull request DID.
# A branch outside the vocabulary has already been refused, so these run on a name that is in it.
#
# What a pull request files under findings/ is checked whatever its prefix, because a
# finding with a severity nothing can act on is the same defect on every branch.
if [[ -n "$added_findings" ]]; then
  check_added_findings "$added_findings_text"
fi
# The findings/ limit, which is what makes that prefix's low-effort review safe.
case "$branch" in
  findings/*)
    if [[ -n "$changed_paths" ]]; then
      check_findings_confined "$changed_paths_text"
    fi
    ;;
esac

echo "branch-name-policy: '$branch' conforms"
