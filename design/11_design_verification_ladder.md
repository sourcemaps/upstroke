## 11. Verification ladder (P4)

An **attempt** = agent run → gates → review. The ladder:

1. **Gates first** — configured commands (compile, tests, lint), sequential, short-circuit; output tail (8 KB) becomes feedback. Once, before the first gate, upstroke follows the links in the checkout, and a change that leads one out fails like a red gate. A gate would work through that link on files that are not part of the change: `npm ci` empties the operator's own `node_modules`. "The link check" below has the rules and the limits. Gates are what make cheap models affordable: objective, free, and they catch most small-model failures before any frontier tokens are spent. Evidence-gate axes adopted from the field's best practice: **an empty diff can never pass** ("done" claims require changed code), red tests block, and **test provenance is enforced for Test tasks — a new test must fail on the base commit and pass on HEAD**, or it proves nothing. The **secret-leak axis belongs here too, not with the reviewer**: added lines are checked for credential shapes deterministically, or by a scanner the user configures as a gate command. A regex beats a frontier model at this, costs nothing, and runs on every attempt — model judgement should carry the axes that actually need judgement.
2. **Review** — a read-only worker profile receives task + acceptance + conventions brief + the complete engine-captured diff, and is instructed to reply with nothing except one `json`-labelled fenced verdict (`pass`, `reasons`, `required_changes`). That complete trimmed envelope is the authority boundary: prose, bare objects, examples, extra fences, and trailing commentary are not verdicts, even when they contain a filled `pass: true` object. One re-ask follows an unparseable answer, then it counts as failure. Each pass has an independent wall-clock budget (90 minutes by default), and the re-ask shares that pass's deadline rather than starting a second clock. A diff above the complete-review limit refuses before reviewer spend and must be split; upstroke never drops paths and calls the remainder reviewed. The reviewer prompt includes an anti-sycophancy instruction: its job is to find reasons to fail, not to agree.
3. **Cross-vendor second opinion** — for paths matching configured globs, a second reviewer from a *different model family* judges the same diff (e.g. GPT-via-Copilot reviewing Claude-written code). Different families share fewer blind spots; one Copilot subscription makes this a `--model` flag rather than a second product. Both verdicts must pass, and the two reviewers are **independent** — neither is told the other's verdict, because a reviewer who knows the change was already approved stops looking. Turned on per override with `second_opinion = "different-vendor"` rather than applied to every blast-radius path by default: §11.5's cost argument applies here too, and an unrecognised value for that key is a hard config error, because a typo must not silently delete a verification layer. **"Vendor" here means model family, not CLI**: Copilot serves Anthropic models too, so an agent-id comparison would happily pair `claude-opus-5` with itself through a different harness and keep every blind spot. Where the configured second opinion cannot resolve — no other family at that tier has an adapter that probes — the run refuses at pre-flight rather than quietly running one pass.

   The same family axis settles a defect this ladder had until step 9: at the frontier rung the implementer's binder and the reviewer's binder resolve identically, so **a frontier task was reviewed by the model that wrote it**. The reviewer now rebinds to a different family whenever it would otherwise be the *same model* (exact identity, not family similarity — sonnet judged by opus is a genuine second look). That rebind is opportunistic: on a single-vendor install it warns — naming the tasks — and reviews same-model rather than refusing, because nobody asked for it. A configuration can turn the rebind off with `[routing] review = { cross_family = false }`, with the same kind of warning, naming the reviewer that will judge its own model's work; a configured second opinion is unaffected. It is also suppressed when a second opinion is already configured for the task — rebinding there would resolve both passes onto the same different-family model and drop the original family's review entirely, which is worse than the self-review it was avoiding. Who reviews is recorded in `run_started`, so a CLI installed between a run and its resume cannot quietly become its judge; a log that predates that record re-derives and says so, because an *absent* record is not a record of "no reviewers". The recorded cross-family reviewer stays opportunistic on resume too: refusing to continue over a judge that may never have judged anything costs more than it protects, and the per-attempt record names who judged each attempt either way. A schema 4 run is stricter: it keeps every reviewer it recorded, and no other model takes the place of one that can't run. If the Codex CLI doesn't list a recorded Codex reviewer's model, lists it as retired or lists it without the review's effort, the run isn't created, or a saved one doesn't go on ([§17](17_design_configuration_reference.md)).
4. **Retry, then escalate** — failure feedback (gate log or `required_changes`) goes back to the *same rung* via session resume where the adapter supports it (in-context feedback lands far better than a fresh start); `attempts_per` exhausted → next rung, fresh session, accumulated feedback summary included. Chain exhausted → **the human is the top rung**: an `Unblock` question with full context. Declined or unanswered under CI mode → task `Failed`, dependents `Blocked`, independent work continues.
5. **Security lens (v0.2)** — the cross-vendor second opinion generalizes the reviewer from a single pass into a **list of passes, each with a lens and a pass rule** (shipped in step 9: passes run in order, short-circuiting like gates, and each receives the frozen per-pass review timeout); a mandatory security review is then that same mechanism with an adversarial prompt and, ideally, a different model family. Scoped through the existing blast-radius overrides rather than applied globally: a mandatory frontier security pass on every task roughly doubles review spend, while scoping it to `src/auth/**` and `migrations/**` costs almost nothing and hits where blast radius already said to look. **Its ladder dispatch differs deliberately** — a security finding must never enter the retry-until-it-passes loop, which is how a real finding gets laundered into a commit. It goes to an `Unblock` question with the finding attached instead of round the rungs again.

### The link check

Only this section has the exact rules. Other documents sum them up.

**When.** The check is made once, before the first gate, and again when a change is checked again on
a head that has moved. No gate or review runs on a change that fails it, and the worker is told which
link it is. The failure is recorded as the first gate's, although that gate did not run. Where a
build still resumes a run of event schema 1 to 3, the sequential engine starts that run's gates
without this check.

**Two ways.** Links are followed on two ways. The way as the system goes takes a target name by name
and goes through each link it meets. The way by the text first shortens every target: a `..` takes
away the name right before it, whatever that name is, as Node's `realpathSync` reads a target. Both
read a target from the folder its link stands in. Neither stops at a file, at a name that is not
there or at one the system refuses, because Python's `realpath` and `realpath -m` go on past them;
below such a place nothing is looked up, and no name there counts as altered. Both end where they
leave the checkout. A target is still read whole where its link is met, by rules 2, 7 and 11, also
the part that the way does not come to; nothing else after that place is asked. An absolute target
leaves the checkout, wherever it leads. On Windows so does one that starts with a slash, a backslash
or a drive.

**Altered.** A name is altered when the change added, removed or replaced what is there, or gave a
link there another target. A file whose content alone changed is not altered, nor is a submodule at
another commit. A folder is altered when every file, link and submodule in it is. What upstroke
cannot tell counts as altered:

- every name, when the change holds a file name with a backslash or without UTF-8, or names
  something that is listed under another spelling in a folder that is still there;
- a name on a way that the file system finds but lists under another spelling;
- a name on a way under which nothing is, or that the system refuses, when the change took a name
  out of the same folder that can have been the same: the two differ only in the case of ASCII
  letters, or one of them has a character beyond ASCII, a control character, a `~` or a `:`, or ends
  in a dot or a space;
- on Windows, for rule 1 alone and when no other name on the way is altered, a name under which
  nothing is: programs of Cygwin and MSYS can have found a link there before the change.

On Windows a name that the checkout does not list is taken for another spelling when it, or a folder
it is in, is odd (rule 9).

**When a link counts.** One such link fails the change.

1. The link leaves the checkout on one of the two ways, and it or a name on that way is altered.
2. The link is altered, and its own target has a `..` after a name, as in `a/../b`, wherever it
   leads. Programs read that in different ways, and the target can be written without it.
3. The link stays inside as the system goes, it or a name on that way is altered, and a target on
   that way has a `..` after a name. A program can mix the two readings, as Node's `require` does: it
   first asks the system whether there is an end and then shortens the target by its text.

Whoever made it and wherever it leads, a link also counts when one of its ways

4. comes to a 65th link, where the link itself is the first and one that is met again counts again:
   no system follows as many, but some programs do;
5. goes round in a loop, so that it comes to a link again while it is still in that link's target. A
   program can leave the loop at any of its links, and Python's `realpath` takes what comes after a
   double slash there for a whole path. No system opens such a link, unless it goes round only by the
   text; Node's `realpathSync` does not come to an end on that one;
6. as the system goes only, comes to the same link twice in the same text (on Windows with `\` read
   as `/`), which is one target, as it is written, with what was still to come after it.
   `realpath -m` of GNU coreutils 8.32 takes that for a loop, also where the way has an end, and
   goes on from the wrong folder;
7. has targets of more than 4,095 bytes in all (1,023 on macOS), each counted whenever it is read:
   that program loses the rest of a text that long;
8. comes to a link under a spelling the checkout does not list, as a file system that ignores case
   allows. Programs tell links apart by the name or by the file, and some do not find every spelling.

On Windows a link counts like that too when one of its ways

9. has an odd name in a target: one with a character that Windows refuses or one from U+F000 to
   U+F0FF, or one that starts with a space or ends in a dot or a space. The programs of Cygwin and
   MSYS can take it for another, so the way by the text does not drop it either;
10. comes to a name under which nothing is, while a link stands under the same name with `.exe`,
    `.lnk` or `.exe.lnk`. Cygwin and MSYS look under the first two endings, and runtimes through 3.5.x
    look under the third; the check counts all three, including a folder link, on every Windows run;
11. goes past a link with more of the way after it and later comes to a link whose target, as that way
    reads it, has a `..`. On the way by the text a `..` that falls away inside that target does not
    count. Behind a link to a folder Python's `realpath` can read the later one from the folder a path
    names, and where it goes from there is not followed. Where the first link leads is not asked, so
    one to a file or to nothing counts as well.

**What this costs.** Rule 3 can fail a harmless change, or two harmless ones once they meet in the
merged result, but only in a repository that already has a link with a `..` after a name in its
target. The worker puts back what it altered; where the task needs that, only the operator can help,
by writing that target anew. While the repository has a link that counts by rules 4 to 11, or by
rule 1 or 3 for a name that is listed under another spelling or, on Windows, is taken for one, every
change with gates fails, also where no program goes wrong, until the operator corrects it or takes
it out. The same holds on Windows for a link that leaves the checkout past a name under which
nothing is.

**Lookups.** On Linux and macOS a path that the check has to look at fails the attempt when it is too
long for the system with the checkout's folder in front, whoever made it. That can be a folder, a
link, a name on a link's way, or one that the change took out of a folder that is still there. Git
itself can write such a path, up to 4,095 bytes on Linux. On Windows an error for the length of a path
stops the run; the check asks there in a form that can be far longer than a path that Git for Windows
writes, and for each name as it is written, also one that ends in a dot. Any other error, such as one
of the disk or a refused access, stops the run and is never read as a missing name. So does a listed
entry that is not found, or that is found as a link and is listed as none, or the other way round, and
on Windows a file that only programs of Cygwin and MSYS take for a link; Git for Windows writes none.
On Windows, a listed reparse point that Rust treats as something other than a symlink stops the run.
The scan lists a top-level `.git` folder and skips its contents.

**What stays open.**

- Any other link that led out before the change is the operator's, and does not count while neither it
  nor a name on its way is altered.
- A program that applies a target to another folder can still be led out: one that copies the link
  as it is, or one that joins the target by its text to a path with a link still in it, as Node's
  `fs.promises.cp` does, as Perl's `File::Find` can do on its own when it is told to follow links,
  and as `realpath -m` of GNU coreutils 8.32 does with some paths that a gate writes itself. With
  `docs/current` a link to `versions/v2` and `docs/versions/v2/img` one to `../../../assets/img`, a
  link `logo` to `docs/current/img` is correct, and `File::Find` leaves through it; a rule against
  that would refuse changes to correct links, and of the rules that were looked at and let
  `docs/versions/v2/img` pass, only a walk that goes on into every folder it reaches closes both
  ways through `File::Find` that are known every time, which is a change of its own.
- A program that mixes the two readings so that it meets an altered name only off the way as the
  system goes. None is known.
- A program of Cygwin that goes by the text only when the system finds no end, when a change takes
  `tool.exe` away. None is known.
- A link that a gate's own script makes later.
- The check asks where a link leads, not what a gate's command makes of a name. A shell drops line
  breaks at the end of `$(…)`, quoted or not, and splits an unquoted one at spaces, so an odd name can
  send the command to another folder, with or without a link.
