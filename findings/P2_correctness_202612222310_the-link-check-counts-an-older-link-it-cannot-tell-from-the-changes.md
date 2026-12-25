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
   Every link that leads out counts, and so does every one whose target has a `..` after a name: a
   link the change made counts for that wherever it leads, and the check cannot tell whether the
   change made it.
2. **The change brought everything there is in a folder on the link's way,** and the link leads out
   past it, as in `folder/../../outside`, or a target on its way as the system goes has a `..` after
   a name. A file the change only edited was there before, and so was its folder. One new file is
   enough where the folder holds nothing else. The check does not look at what the folder held
   before, so a change that replaced or removed every file of it counts like one that made it.
3. **A name is spelled in another way than the file system lists it.**
   - The change names an entry by a name the file system finds but does not list. Every link that
     leads out counts, and every one whose target has a `..` after a name. A rename that changes
     only the case of a name does this on Windows and macOS, and so does a changed name beyond ASCII
     on a volume that stores another Unicode form.
   - The link's own target spells a name on its way like that: in another case, in another Unicode
     form, or as a short name of Windows. That link counts.
   - Nothing is under a name on the way, and the change took something away in the same folder. The
     link counts when the two names differ only in the case of ASCII letters, or when one of them
     has a character beyond ASCII, a control character, a `~` or a `:`, or ends in a dot or a space.
     Only this one can happen on every system.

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

## A link that takes more than 64 links to come to its end

A walk ends after 64 links, the link itself included, and the link counts then. It does so also when
the operator committed it and no change altered it, because the check does not know where it leads.
No system follows as many, so only a program that follows links itself can use such a link. This is
meant: a few links that each go through the next one twice take more steps than there is time for.
In a repository that holds such a link, every change with gates fails until the link is taken out or
made to take fewer.

The same holds for a link that goes round in a loop, also for one that leads to itself. Programs
leave a loop at different links, and Python's `realpath` takes what comes after a double slash there
for a whole path: `packages` as a link to `packages//home/x` ends at `/home/x` (Python 3.12). No
system opens such a link, except one that goes round only by the text of its targets: with `current`
a link to `releases/v2` and `config` one to `current/../config/prod`, the system opens `config`, but
Node's `realpathSync` does not come to an end (tried with Node 22). In a repository that holds a
loop, every change that has gates fails until the operator takes it out. The failure lists the links
of the loop and those that lead to it, ten at most, each with its target. The ones to take out are
those that lead back to themselves.

The same holds for a link whose way meets one link twice in the same text, which is one target with
what was still to come after it. `realpath -m` of GNU coreutils 8.32 takes that for a loop, keeps
the link as a plain name and reads the next targets from the wrong folder. The text is compared as
it is written, so `k/k/N` and `k/k/./N` are two. It takes a text with one name in it twice, as in
`k/k/N`, or a real loop. The check does not work out where that program ends. The same holds when
the targets on a link's way have more than 4,095 bytes in all, 1,023 on macOS. That program keeps
the text it still has to read in a buffer as long as a path of the system. When a text does not fit,
it loses what was still to come, and can take a link for one of a loop after that. The check adds up
whole targets, so it also counts a link whose texts would each have fit.

The same holds for a link whose way meets another link under a spelling the checkout does not list:
another case, another Unicode form, a short name of Windows. Spell the target as the checkout lists
it. A folder or a file under another spelling is no reason. On a volume that stores names in another
form than Git (HFS+), a link that goes by a name beyond ASCII to another link cannot be spelled
right.

The same holds on Windows for a link when a target on its way has a name that the programs of Cygwin
and MSYS can take for another: one with `"`, `*`, `:`, `<`, `>`, `?`, `|`, a control character or a
character from U+F000 to U+F0FF, one that starts with a space, one that ends in a dot or a space,
and one where nothing is but a link stands under the same name with `.exe` or `.lnk`. A changed name
of the first kinds that the checkout does not list makes every link count that leads out, also when
the change only removed it. An older link to an absolute target is not meant: it does not count
while no change alters it or a name on its way. What those programs do with such names was not
tried. The names in the checkout's list are looked up as they are written, also one such as `foo.`
or `aux`, which Git for Windows writes only with `core.protectNTFS` off. Two links in one folder
whose names differ only in case are not told apart where Windows ignores case; it lets no program
make such a pair unless an administrator has allowed it (from memory).

On Windows a name where nothing is counts as altered where the way leads out, but by itself not for
the rule about a `..` on the way. So an older link that leads out past such a name makes every
change with gates fail, until it is corrected. A correct link also counts there, in every change
with gates, when its way goes past a link with more of the way after it and then comes to another
link with a `..`. `logo` to `docs/current/img` is one, where `img` is a link to
`../../../assets/img`. Point it straight at its end. A way through a linked folder with no such link
behind it is no reason. The links of a macOS framework are of that kind. Where the first link leads
is not asked, so a way past a link to a file counts too. With `base.txt` a file, `d/t` a link to
`../base.txt` and `d/alias` one to `t`, a link `preview` to `d/alias/notes` makes every change with
gates fail, though it has no end and no target leads out. The worker cannot cure that. The operator
corrects `preview` or takes it out. A file that only programs of Cygwin and MSYS take for a link
stops the run: use Git for Windows. Python 3.12.3's own functions ran on Linux, with stand-ins for
opening a path and reading a link. None of these programs was tried on Windows.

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

The worker is told the link, the name and what to do, and tries again.

- Case 1: give the file another name, or leave it as it was.
- Case 2: keep one file of the folder under its name, or put the change's files into another folder.
- Case 3: spell the name as it was before, or leave the entry as it was.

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
