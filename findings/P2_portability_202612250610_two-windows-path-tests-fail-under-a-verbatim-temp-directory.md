---
id: PR807-VERBATIM-TEMP-PIPE-FIXTURE
severity: P2
disposition: deferred
category: portability
pr: 807
reviewed_sha: ed32e528dc901a983c4b297a1c2491a08a511c16
location: src/capacity_serve/win_pipe.rs:3555
provenance: introduced_by_feature
first_bad: 2390ef3a0dec10bc766bde6562cbf23a139a9de4
guard: the next pull request for the capacity service's Windows pipe (W2), which changes this file
---

# Two Windows path tests fail when the temporary directory has the `\\?\` prefix

## Failure sequence

Found by the frontier review of #807 at `ed32e528`, by reading. Nobody has run either test with such
a temporary directory.

1. The temporary directory is written with the verbatim prefix, such as `\\?\C:\Temp`. The scratch
   tree that a test makes below it keeps the prefix.
2. `one_directory_has_one_endpoint_however_it_is_spelled` makes its serve directory there, and that
   succeeds. It then expects two more spellings to open it (line 3555): one with `/` after the path,
   and one with `/` in place of every `\`.
3. In a path with this prefix `/` is an ordinary character and no separator. So the first spelling
   does not name the directory. The second begins with `//?/C:/`, and `WidePath::checked` refuses it
   for its colon, as it is meant to.
4. The test fails, although the transport follows its own rule.

`a_directory_link_is_refused_however_its_path_ends` has the same fault (line 3173). It puts `/`
after the path of a link and expects the refusal of a link, but with the prefix that path does not
name the link.

The transport is not at fault. Without the prefix both tests hold, and they pass on hosted Windows.
The other tests of the file were read for the same fault, and none has it.

## What the change that takes this up should do

Repair both tests, and leave the transport as it is:

- Both make their directory below
  `crate::workspace_manager::fixture::canonical(&std::env::temp_dir())`, which takes the prefix off.
  Their spellings with `/` then start from an ordinary path, however the temporary directory is
  written.
- The first test builds the `\\?\` spelling of its directory itself and checks that it names the
  same pipe. Then every Windows run covers the prefix, the hosted ones too.
- The refusal of `//?/C:/` and its test stay.
