---
id: PR801-WINDOWS-ARGV-BOUND
severity: P2
disposition: accepted-risk
category: portability
pr: 801
reviewed_sha: 949e45ea982a17bbc0c1ec1ca66f0ded45507299
location: src/workspace_manager.rs:1160
provenance: introduced_by_feature
first_bad: 913aa39cd8cbf3838d8f96bdb7953b8423a406af
guard: the next change to how the engine switches configured programs off
---

## Failure sequence

Found by the frontier review pass on #801 at `949e45ea`, by reading the code.

1. On Windows, the user's Git configuration names many filters. Every command the workspace
   manager runs in a slot, except the few that need no switch, gets four `-c` settings for each
   of them (`process=`, `clean=`, `smudge=` and `required=false`), one for each merge driver
   (`src/workspace_manager.rs:1160`) and one for each hook the configuration names, also when no
   path of the repository uses them.
2. A hundred filters with names of 64 characters need 33,900 characters for these settings.
   Windows takes a command line of at most 32,767. Many merge drivers or hooks do the same.
3. Git does not start. The command fails and the run stops, whichever task was being captured.

## Note

The length is calculated from the settings' text. It was not run on Windows. `CHANGELOG.md`
names the limit. Just below that limit Git starts, but a Git that it starts itself could miss the
last switches, because each takes one character more in the variable that carries them (read, not
run). `core.hooksPath` and the five hook events come first.

## Why it is accepted

The failure is safe: Git does not start, so no configured program does either. The two other
ways that were looked at are worse. Switching off only the filters a path uses leaves a gap,
because an attribute can appear between the look and the command. Settings passed through
`GIT_CONFIG_COUNT` lose to a `-c` that Git's caller handed down.

## What the change that takes this up should do

Keep every configured filter, merge driver and hook switched off by name on every command that
gets the switches today, and keep the settings above any that are inherited. Bring the length
below the limit, or refuse with a message that names the number of configured filters before Git
is started. Show it on Windows with a hundred filters.
