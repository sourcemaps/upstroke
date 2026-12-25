---
id: PR804-LINK-READ-FROM-ANOTHER-FOLDER
severity: P2
disposition: deferred
category: security-trust
pr: 804
reviewed_sha: b736fae4adf4644562842069462ed1a3a2152c41
location: src/engine/topology/attempt/judge/links.rs:363
provenance: introduced_by_feature
first_bad: f22736334ae2cf9b247ac6b7e70f86a525ce2529
guard: a repair that also covers a link copied into another folder; until then a_link_is_read_from_the_folder_it_stands_in pins the limit
---

# A link that is read from another folder can lead a gate out

## Failure sequence

Before the first gate, upstroke follows every link in the gates' checkout, each one from the folder
it stands in. A program that applies a link's target to another folder can end somewhere else.

**Through a second link.** A change adds two links: `x` to `a/b`, and `a/b/A` to `../../outside`.
Both stay inside, because `a/b/A` is the folder `outside` at the top of the checkout, so the check
passes them. A program that reaches the second link as `x/A`, and joins its target to that path by
the text, gets `x/../../outside`. That lies beside the checkout. Tried on Linux with Node 22 and
Python 3:

| What reads `x/A` | Where it ends |
|---|---|
| the system, `realpath`, Node's `realpathSync`, Python's `os.path.realpath` | inside |
| `path.resolve(path.dirname(p), fs.readlinkSync(p))`, and the same in Python | beside the checkout |
| Node's `fs.promises.cp('x/', 'dist', { recursive: true })`, and `cpSync` with a `filter` | it writes a link `dist/A` that leads beside the checkout |
| Node's `cpSync` without a `filter` | inside |

On Windows Python's `realpath` goes the second way too when the system cannot open the end of `x/A`.
A link in the checkout that leads that way, such as `s` to `x/A`, counts there, whoever made it. A
path `x/A` that a gate writes itself is not looked at. Python 3.12.3's own functions ran on Linux,
with stand-ins for opening a path and reading a link. Nothing was tried on Windows.

**Through a program that does it alone.** Perl's `File::Find` with `follow` or `follow_fast` joins a
link's target by its text to the path on which it met the link. Add a third link, `s` to `x/A`. For
the system all three stay inside, and the check at `2c6e2adb2b87d148f0660ca1e937a51b0545cfb5` passes
them. A script that gives `File::Find` only the checkout's folder then goes through `s` to the
folder `outside` beside the checkout, and reads the files there. Tried on Linux with Perl 5.38.2 and
`File::Find` 1.43. Without `follow`, or without `s`, it stays inside. `File::Find` hands what it
finds to the script, so a script that changes or deletes it would do that beside the checkout too.
Only reading was tried.

That a standard library does this alone is why the finding is a P2. Before this check there was
none, so any link of a change could lead a gate out. The check narrows that and does not close it.

**Through a copy.** One link is enough. With `a/b/A` as above, `cp -r a/b dist` writes `dist/A` with
the same target, and from there it leads beside the checkout, for the system too.

**Through a path that a gate writes itself.** `k/k` leads to `d/e`, `k/d/e/N` to `../../M`, `k/M` to
`k/k/N`, and `k/d/e/k/N` to `../../../../file.txt`. Each link stays inside, and the check passes
them. At the top of the checkout, `realpath -m k/k/N` of GNU coreutils 8.32 gives a `file.txt`
beside the checkout; 9.4 gives the one in it. The old version keeps `k/k` as a plain name and reads
the last target from there. A link with the target `k/k/N` counts; a path in a gate's own command is
not looked at.

So a build script that copies a folder can leave a link that leads out. A later step of a gate that
follows it reads or changes files beside the checkout.

## Why it stays

Take `docs/current`, a link to `versions/v2`, and a new link `docs/versions/v2/img` to
`../../../assets/img`. The new link is correct. But it has three `..`, and `docs/current` has two
names, so it leads out when it is read as `docs/current/img`. No rule that was looked at closes the
gap and leaves such changes alone:

| Rule | What it does here | What it misses |
|---|---|---|
| Count a link whose target has more `..` than the shortest path to its folder has names | refuses the change, and the link has no other correct spelling | copied links; it covers chains of links, later changes and older links, and letter case needs one more lookup |
| The same, but only when the change adds the link that makes the path shorter | passes it, but refuses a release that adds `v3` and moves `docs/current` to it | two changes, one after the other |
| The same, but only when something is at the place outside | passes it | the answer depends on the machine, is wrong for containers, and an earlier gate can make the place |

On Windows a link such as `s` counts, whoever made it. The same rule on every system would refuse
every change in a repository that holds a correct link such as `logo` to `docs/current/img`. Copies,
and paths that a gate writes itself, would stay open all the same.

Only a check that refuses every `..` would cover the copies, and with them it would refuse ordinary
links such as `packages/app/LICENSE` to `../../LICENSE`. A change that means harm has easier ways:
its own code runs in the gates, as the operator's account (README, "Security").

Item 1 of `design/11_design_verification_ladder.md` states the limit.

## What the change that takes this up should do

Cover the copies too, and not only the way through a second link. Keep the test
`a_link_is_read_from_the_folder_it_stands_in` green: it holds the example with `docs/current`.
