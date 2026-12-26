---
id: LINK-CHECK-COUNTS-AN-OLDER-LINK-IT-CANNOT-TELL-FROM-THE-CHANGES
severity: P2
disposition: deferred
category: correctness
pr: 804
reviewed_sha: d2b9572b2426db7ffe6b1dc35c2f058511e58c3b
location: src/workspace_manager/inspect.rs:473
provenance: introduced_by_feature
first_bad: f22736334ae2cf9b247ac6b7e70f86a525ce2529
guard: a read of the changed paths that gives their raw bytes, and one of the head the change was made on, in the workspace manager
---

# The link check refuses a change for an older link it cannot tell from the change's own

## What happens

Before the first gate, upstroke follows the links in the gates' checkout. A change that leads one
out of it fails. A link the operator committed before does not count while the change alters neither
it nor a name on its way. The check knows the change by its list of changed paths
(`changed_paths_pausing`), and by what the checkout holds. In three cases those two do not tell
whether the change altered a name. Then the older link counts, and a change that did nothing to it
fails.

1. **The list cannot be read.** It holds a file whose name has a backslash in it or is not UTF-8.
   Every link that leads out counts, and so does every one with a `..` after a name in a target on
   its way as the system goes, its own included: the check cannot tell whether the change altered
   it.
2. **The change brought everything there is in a folder on the link's way,** and the link leads out
   past it, as in `folder/../../outside`, or a target on its way as the system goes has a `..` after
   a name. A file the change only edited was there before, and so was its folder. One new file is
   enough where the folder holds nothing else. The check does not look at what the folder held
   before, so a change that replaced or removed everything in it counts like one that made it.
3. **A name is spelled in another way than the file system lists it.**
   - The change names an entry that is listed under another spelling, in a folder that is still
     there. The same links count then as in case 1. A rename that changes only the case of a name
     does this on Windows and macOS, and so does a changed name beyond ASCII on a volume that stores
     another Unicode form.
   - A target on the link's way spells a name like that: in another case, in another Unicode form,
     or as a short name of Windows. The link then counts as in case 2, whatever the change, and
     always when that name is a link's (rule 8).
   - Nothing is under a name on the way, or the system refuses it, and the change took something
     away in the same folder. The link counts as in case 2 when the two names differ only in the
     case of ASCII letters, or when one of them has a character beyond ASCII, a control character, a
     `~` or a `:`, or ends in a dot or a space. Only this one can happen on every system.

Case 3 was found by reading, and unit tests pin it with a made-up file system. No run on Windows or
macOS has shown it.

## A link that leaves only by the text of its target

The check follows each link twice: as the system does, and with a name and the `..` after it dropped
from every target first, as Node's `realpathSync` does. A target such as `d/../../outside`, where
`d` is a link to a folder two levels down, stays inside for the system and leaves only the second
way. A change that adds or alters such a link fails, also in a repository where no gate runs a
program that reads a target like that. This is meant: the check cannot know what a gate runs. The
worker is told so, and gets out of it with a target that has no `..` after a name.

An older link also counts, wherever it leads, when a target on its way has a `..` after a name and
the change altered a name on that way as the system goes. Take `older`, a link to `h/../../outside`,
with nothing under `h`: Node finds nothing. When a change adds `h` as a link to `c/d`, the system
ends inside the checkout, and Node's `require` loads a file from the folder beside it (tried with
Node 22). The check does not work out which program mixes its readings, so such a link counts also
where both readings stay inside. The worker puts back what it altered. Where the task needs that,
only the operator can help, by writing the target without that `..`.

So two harmless cases are refused, both only in a repository that already has a link with a `..`
after a name in its target. In the first, `logo` is a link to `assets/../img/logo.png` and nothing
is under `img`: a change that adds `img/logo.png` fails, although both readings end at that file. In
the second, `s` is a link to `d/x` and `lib/x` a link to `q/../r`: one change adds `d` as a link to
`e`, another one `e` as a link to `lib`. Each passes alone, and their merged result is refused,
although both readings end at `lib/r`. None of the 270 links in four usual layouts has such a target
(pnpm, npm workspaces, a virtual environment, a macOS framework).

## A link that counts whoever made it

Rules 4 to 11 of "The link check" in design 11 count a link whoever made it. While such a link is in
the repository, every change with gates fails. The failure lists the links, ten at most, each with
its target. The conditions stand in design 11 alone. The operator gets out of it like this:

| Rule | What to do |
|---|---|
| 4, too many links | Take the link out, or make it take fewer |
| 5, a loop | Take out the links that lead back to themselves. The others in the list only lead to them |
| 6 and 7, the same text twice, long targets | Point the link straight at its end, or take it out if it has none. Whole targets are added up, so a link counts too whose texts would each have fit |
| 8, another spelling | Spell each target on the way as the checkout lists it. On a volume that stores names in another form than Git (HFS+), a link that goes by a name beyond ASCII to another link cannot be spelled right |
| 9 and 10, odd names on Windows | Write the target that has the name without it. Renaming the link with `.exe` or `.lnk` is enough only where the way stays inside |
| 11, a `..` behind a link on Windows | Point the link straight at its end, or take it out if it has none |

A loop by the text alone can be a link that works: with `current` a link to `releases/v2` and
`config` one to `current/../config/prod`, the system opens `config`, but Node's `realpathSync` does
not come to an end (tried with Node 22).

Rule 11 hits correct links. `logo` to `docs/current/img` is one, where `docs/current` is a link and
`img` one to `../../../assets/img`. With `base.txt` a file, `d/t` a link to `../base.txt` and
`d/alias` one to `t`, a link `preview` to `d/alias/notes` counts, though it has no end and no target
leads out. The links of a macOS framework do not count.

On Windows an older link that leads out past a name where nothing is makes every change with gates
fail too, until it is corrected. Two links in one folder whose names differ only in case are not
told apart where Windows ignores case; it lets no program make such a pair unless an administrator
has allowed it (from memory). Python 3.12.3's own functions ran on Linux, with stand-ins for opening
a path and reading a link. No program of Cygwin or MSYS was tried, and nothing was tried on Windows.

## A path that is too long to look at

This is about Linux and macOS. Git writes a checkout from inside it, so a path there can be longer
than the system takes with the checkout's own folder in front. On Linux these are paths of about
3,960 to 4,095 bytes, where that folder's name has 135. The check cannot look at a folder or a link
with such a path, so every change that has gates fails while one is there, whoever made the path. A
plain file does no harm as long as its folder can be listed and no link leads to it. A change that
removes such a path passes when the folders it was in go with it. When one of them stays, the check
looks for the next name in it, and fails the change if that is still too long. The worker is told to
shorten a path of its own. The operator has to shorten one that was there before.

On Windows the check asks for each path with `\\?\` in front. In that form a path can be far longer
than any that Git for Windows writes (read in the source of 2.50.1, not tried), so no checkout is
known in which one is too long. Should Windows refuse a path for its length all the same, the run
stops, as for any other error of a lookup.

## How a run gets out of it

The worker is told the link and what to do, and tries again.

- Case 1: give the file another name, or leave it as it was.
- Case 2: keep one file of the folder under its name, or put the change's files into another folder.
- Case 3: spell the name as it was before, or leave the entry as it was. Where an older link's
  target has the other spelling, only the operator can help, by writing it as the checkout lists it.

Where the task needs exactly that change, the run cannot do it. The operator then points the link at
a path inside the repository, or makes that commit by hand.

## What the change that takes this up should do

- Read the changed paths with their raw bytes, so that the list always exists.
- Ask the head the change was made on whether it had the folder, instead of concluding it from the
  files that were left alone or only edited.
- Keep the third case as it is unless the file system can say which entry a name stands for. A name
  that is not understood must not let a link through.
- Read such a path from a folder on its way that is held open: `/proc/self/fd` on Linux, `openat` on
  macOS, which needs a place in `effects/`.
