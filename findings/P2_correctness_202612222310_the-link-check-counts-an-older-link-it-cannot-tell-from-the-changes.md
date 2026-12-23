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
   Every link that leads out counts.
2. **The change altered every file of a folder on the link's way,** and the link goes into that
   folder and out of it again, as in `folder/../../outside`. One changed file is enough where the
   folder has only one. The list looks the same when the change made the folder. This departs from
   the approach that was set for the check: there an edited file in a folder on the way was not to
   count.
3. **A name is spelled in another way than the file system lists it.**
   - The change names an entry by a name the file system finds but does not list. Every link that
     leads out counts. A rename that changes only the case of a name does this on Windows and
     macOS, and so does a changed name beyond ASCII on a volume that stores another Unicode form.
   - The link's own target spells a name on its way like that: in another case, in another Unicode
     form, or as a short name of Windows. That link counts.
   - Nothing is under a name on the way, and the change took something away in the same folder. The
     link counts when the two names differ only in the case of ASCII letters, or when one of them
     has a character beyond ASCII, a `~` or a `:`, or ends in a dot or a space. Only this one can
     happen on every system.

Case 3 was found by reading, and unit tests pin it with a made-up file system. No run on Windows or
macOS has shown it.

## How a run gets out of it

The worker is told the link, the name and what to do, and tries again.

- Case 1: give the file another name, or leave it as it was.
- Case 2: leave one file of the folder as it was, or put the change's files into another folder.
- Case 3: spell the name as it was before, or leave the entry as it was.

Where the task needs exactly that change, the run cannot do it. The operator then points the link at
a path inside the repository, or makes that commit by hand.

## What the change that takes this up should do

- Read the changed paths with their raw bytes, so that the list always exists.
- Ask the head the change was made on whether it had the folder, instead of concluding it from the
  files that were left alone.
- Keep the third case as it is unless the file system can say which entry a name stands for. A name
  that is not understood must not let a link through.
