# `src/capacity/handler.rs`

Extended notes for [`src/capacity/handler.rs`](../../../src/capacity/handler.rs).

[Source on GitHub](https://github.com/sourcemaps/upstroke/blob/master/src/capacity/handler.rs).

The code defines current behavior. These notes preserve contracts and implementation
history. Search each backticked heading fragment separately in the source.

## Module

This module holds the capacity handler's decision ledger (DESIGN.md §27): the
records of what the handler answered, and the `Ledger` that follows them, in
order, to the grants still open. It is pure, like the protocol beside it: it
opens no file, socket or process, reads no clock and no environment variable,
and keeps no state outside the `Ledger` value its caller holds.
