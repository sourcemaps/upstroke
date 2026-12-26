## 15. Dependencies and features

A new dependency has a concrete benefit over the standard library or an existing dependency, and
the pull request weighs maintenance status, licence, security history, transitive cost, build
effect, MSRV and target support in proportion to risk.

- `Cargo.lock` stays committed; a dependency change updates only the entries it requires.
- Enable the smallest stable feature set that provides the behaviour: no broad default features,
  and no fragile hand-built substitute for a crate's supported setup.
- Feature flags are additive and compile in every combination CI claims; a feature never selects
  incompatible meanings for one API.
- Dependency types do not leak through a public API unless they are deliberately part of the
  contract.
- CI actions are pinned to a full commit SHA with the version in a comment; a tag is not a pin.
- The crate builds without a build script; introducing one, or a proc-macro dependency, names the
  new compile-time supply-chain surface in the pull request.
- No dependency introduces model-API or engine HTTP behaviour (`DESIGN.md` §4), even behind a
  feature. The capacity tracker, which is outside the engine and may speak HTTP, does it through a
  `curl` subprocess so that this stays true of the whole dependency set: the crate links no HTTP
  client and no TLS stack.

`cargo deny` is the intended mechanism for the licence, advisory and source checks; until its
configuration lands they are review duties.

Enforced by: the locked MSRV check and all-feature builds; `every_workflow_pins_every_external_action_to_a_full_commit_sha`,
`cargo_lock_links_no_http_or_tls_client_crate`, `cargo_toml_pins_release_overflow_unwind_lints_and_tokio_features`,
and `no_repository_file_adds_a_host_unit_the_macos_cross_checks_cannot_reach` in `src/effects/tests.rs`;
licence/advisory checks by review until `cargo deny` lands.
