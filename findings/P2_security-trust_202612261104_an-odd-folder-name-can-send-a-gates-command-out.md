---
id: PR804-RESOLVED-LINK-NAME-READ-AS-SHELL-TEXT
severity: P2
disposition: deferred
category: security-trust
pr: 804
reviewed_sha: ab336e36fd37e69fb1bb6e4b24e1e8b26335379f
location: src/engine/topology/attempt/judge/links.rs:828
provenance: pre_existing
first_bad:
guard: a change that decides which names a change may add, with a link or without; until then "The link check" in design 11 names the limit
---

# An odd folder name can send a gate's command out of its checkout

## Failure sequence

A gate's command turns a name into text, and a shell cuts or splits that text. A change chooses the
name, so it can choose where the command works. A command that deletes files then deletes the
operator's.

**Through a link.** The link ends inside the checkout, and the link check passes it on Linux and
macOS. A command that asks for one fixed name meets the odd name only this way:

| The change adds | The gate runs | It works on |
|---|---|---|
| `dist`, a link to a folder named `..` and a line break | `rm -rf "$(realpath dist)"/*` | the folder above the checkout, because `$(…)` drops the line break |
| `build`, a link to `d /op/app`, a path in the checkout whose first folder is named `d` and a space | `rm -rf $(realpath build)/*` | `/op/app`, the second word |
| the same | a Makefile with `BUILD := $(realpath build)` and `rm -rf $(BUILD)/*` | the same |

**Without a link.** A command that lists folders meets such a name by itself: `"$(ls -d ..?*)"` and
an unquoted `$(find . -type f -name g)` lead to the same two places.

Tried on Linux, only by listing the paths; nothing was deleted. Without the link check the same
happens.

## Why it stays

| Rule: a changed link counts when a name on its way | Closes | Still goes wrong | Refuses |
|---|---|---|---|
| ends in a line break | the first gate | the other two, as above | no usual link seen |
| ends in a line break or a space | the names above | the last two gates, with a folder `x ..` | no usual link seen |
| gives a word that leads out, once split and expanded | the first two | the Makefile, with `x;cd ..;pwd #` | no usual link seen |
| has any whitespace, glob sign or shell sign | all three | none known of the three | links to `My Docs`, `[id]` or `R&D` |
| the same, only for names the change brought in | all three, within one change | two changes: first the folder, later the link | a change that adds both `My Docs` and a link into it |

No rule on links covers a command that lists folders. A change that means harm has easier ways: its
own code runs in the gates, as the operator's account (README, "Security").

## What the change that takes this up should do

Look at the names a change adds, not only at its links. Decide which names are refused, and count
how many usual repositories have one. Try the three gates above, and the names `x ..` and
`x;cd ..;pwd #`, by listing only.
