# `src/agent/antigravity.rs`

Extended notes for [`src/agent/antigravity.rs`](../../../src/agent/antigravity.rs).

[Source on GitHub](https://github.com/sourcemaps/upstroke/blob/master/src/agent/antigravity.rs).

The code defines current behavior. These notes preserve contracts and implementation
history. Search each backticked heading fragment separately in the source.

## Module

Antigravity CLI (`agy`) adapter for Gemini models (DESIGN.md §16). The prompt goes on stdin, with
no `--print` or `-p`, and the permissions travel as one inline `--settings` object, so this module
writes no file. An effort level the pinned Gemini 4 model does not support is refused when the
command is built, before anything is spent.

`agy 1.5.30` writes its `--help` text to stderr and nothing to stdout, so `checked_help` reads
stderr when stdout is blank. Its `--input-format` line also mentions `--output-format stream-json`,
so `option_advertises` looks for an option's value only in the block that declares that option.
