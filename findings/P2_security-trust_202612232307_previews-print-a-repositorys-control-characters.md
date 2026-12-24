---
id: PREVIEWS-PRINT-A-REPOSITORYS-CONTROL-CHARACTERS
severity: P2
disposition: deferred
category: security-trust
pr: TBD
reviewed_sha: 3c023f8cf194e34de10a25f92157876296f10c22
location: src/validate/render.rs:176
provenance: pre_existing
first_bad: fcf341db1a4089c48e8e1d86f961f82c1f3e8ba2
guard: the change that passes each line of these reports through the terminal guard
---

## Failure sequence

`upstroke validate`, `upstroke run --dry-run` and `upstroke capacity` print text a repository controls with the control characters it holds. The mode under `[routing.strategy]` and the reset time in a run's log reach all three. A plan's task ids, the names of its dependencies and artifacts, its paths and the names of configured gates reach the first two.

A user checks out a repository they do not trust and previews its plan before they spend anything on it. Its settings file holds a mode with a line feed and an escape sequence. The preview then prints a line upstroke did not write, such as a second `ok:` line, or moves the cursor and overwrites lines already shown. The user decides on a preview the repository has changed.

The error text of an agent program that could not be probed reaches the report of `upstroke capacity` in the same way. The two reports are built in `validate::render::report` and `CapacityReport::render`. The reports of `status` and `amend` pass each line through the guard in `util::terminal`, which a564a711607387f779b4166532cb36704517f83f added; these two were left out. The preview has printed such text since the commit `first_bad` names, the capacity report since 35558b22b573d0caef342423ec71aa69403361fc.

## What the change that takes this up should do

Build both reports with the line builder `status` uses, so that a line feed, carriage return or tab inside a text is printed as a space and any other control character as an escape. Measure the widths of the preview's columns on the text as it is shown. Leave the JSON output and the files these commands write as they are.
