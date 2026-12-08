# FEATURE mirror

The reader maps FEATURE mirrors to a typed feature pattern with a mirror layout. Linear patterns, circular patterns, and mirrors share feature seed validation and parameter accounting. Seeds must name preceding typed, unsuppressed features. Mirror planes use the existing PART mirror selection path.

Unsupported Boolean operations, explicit Boolean scopes, reapplication, and unreadable plane selections remain unresolved. Unread parameters retain ParameterUsage losses. Other mirror forms retain the existing refusal path.

Synthetic integration coverage checks the preceding extrude seed, reflection plane, later seed refusal, empty plane refusal, Boolean refusals, reapplication refusal, unread parameter accounting, and the existing history.not-supported replay loss.

The mirror specification includes FEATURE seeds and the decode rule. No open item covers FEATURE mirrors.

Checks:

- rustfmt --edition 2021: passed for changed Rust files.
- git diff --check: passed.
- python3 scripts/check-rust-policy.py: started; no result available at handoff.
- buildq cargo test -q -p cadmpeg-codec-onshape: queued as 1796725283.220007-fe6da504; no test result. The queue reported 57 waiting jobs.
- cargo clippy -q -p cadmpeg-codec-onshape --all-targets -- -D warnings: still to run through buildq after the test job.

Code and documentation are complete. Test and policy results remain unverified. No commit or push was made.
