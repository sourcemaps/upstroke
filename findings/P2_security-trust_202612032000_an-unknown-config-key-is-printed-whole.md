---
id: UNKNOWN-POOL-KEY-NAMED-WHOLE
severity: P2
disposition: deferred
category: security-trust
pr: none
reviewed_sha: b0670b7c4f363809c6dcfab2161f6d41ba0072f9
location: src/config/read.rs:237
provenance: pre_existing
first_bad:
guard: a pools-file test whose pool holds a 65-character unknown key, asserting that the accepted read's warning does not hold the key and names it `<redacted: 65 characters>` as the loader's refusals name a key past LONGEST_QUOTED_NAME (64), and the same for an unknown key in each repository section whose unknown keys are named
---

## Failure sequence

A pools file whose pool holds an unknown key is accepted, and the loader warns ``unknown key `<key>` in [pools.<name>] in <file> (ignored)`` with the key whole, at any length, in `parse_pool`. A credential pasted as a key is printed: `github_pat_` followed by 54 `Z`, the repository's own fake 65-character key, is a valid bare key, and both `upstroke capacity` (on standard output) and `upstroke capacity --windows` (on standard error) exit 0 and print it whole in that warning. The repository file's unknown keys are named whole the same way: in the refusals of `[runner]`, `[capacity]`, `[[gates]]` (an entry missing a key, and an entry with every key) and `[engine]` (`read_runner`, `parse_capacity`, `parse_gates` twice, `parse_engine`), and in the warning for an unknown `[routing]` kind; `upstroke capacity` prints each of them, as a warning or as its error, with the key whole. The refusals that `toml` itself makes name a key up to 64 characters and redact a longer one (`LONGEST_QUOTED_NAME`), so the same pasted key is withheld by one message and printed by the next. It breaks standard 07's "Never include secrets, tokens or sensitive prompt text".

## What the change that takes this up should do

Name each of these keys as the refusals do: whole up to `LONGEST_QUOTED_NAME` (64) characters, and past that as `<redacted: N characters>`, N its character count, inside the same backticks. It is fixed alone, because a `security-trust` finding is never batched (the findings process). `upstroke capacity --windows` returns a refusal without the warnings gathered before it because this warning names the key whole (CW-05); once the warning withholds a long key, CW-05's fix can hand those warnings back.
