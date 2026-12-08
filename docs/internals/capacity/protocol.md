# `src/capacity/protocol.rs`

Extended notes for [`src/capacity/protocol.rs`](../../../src/capacity/protocol.rs).

[Source on GitHub](https://github.com/sourcemaps/upstroke/blob/master/src/capacity/protocol.rs).

The code defines current behavior. These notes preserve contracts and implementation
history. Search each backticked heading fragment separately in the source.

## Module

This module holds the capacity handler's protocol (DESIGN.md §27): its value
kinds, its messages, their writer and their reader, as pure functions over one
line of text.
