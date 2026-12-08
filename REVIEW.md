# Onshape test compilation

- E0599, `derived.rs`, `an_intermediate_part_name_without_a_current_body_is_charged_to_its_feature`: replace `LossKind::as_deref` with `OnshapeLossCode::HistoricalPartName.matches(loss)`.
- E0599, `derived.rs`, `an_intermediate_part_name_that_matches_a_current_body_is_not_charged`: negate the same matcher. `HistoricalPartName` names `history.intermediate-part-name-untransferred` in `loss.rs`. Remove the unused string constant. Message assertions continue to read `loss.message`.
- E0716, `native_operation.rs`, `a_derived_feature_without_a_pinned_reference_stays_native_with_a_loss`: bind the loss vector before borrowing its slice.
- E0716, `native_operation.rs`, `a_derived_feature_without_a_part_studio_parameter_stays_native_with_a_loss`: bind the loss vector before borrowing its slice.
- E0716, `rollback.rs`, `an_unread_rollback_index_names_the_feature_response`: bind the subject vector before borrowing its slice.

Test names, inputs, assertions, and expected values are preserved. Changes are limited to tests. Production code and cadmpeg-ir are unchanged.

# Validation

- `rustfmt --edition 2021` on all three changed Rust files: passed.
- `git diff --check`: passed.
- `buildq run cadmpeg /var/home/ray/builds/worktrees/cm-loss-code-tests -- cargo check -q -p cadmpeg-codec-onshape --tests`: queued as `1796722868.451200-fdbd476e`, with 61 jobs ahead. No compiler result is available.
- `buildq run cadmpeg /var/home/ray/builds/worktrees/cm-loss-code-tests -- cargo test -q -p cadmpeg-codec-onshape`: queued as `1796722891.201823-3bdd3c09`, with 62 jobs ahead. No test result is available.
- `buildq run cadmpeg /var/home/ray/builds/worktrees/cm-loss-code-tests -- cargo clippy -q -p cadmpeg-codec-onshape --all-targets -- -D warnings`: placed after the test command in the same shell; it has not started. No clippy result is available.

The lane rule requires completion without waiting for a queued slot. Compiler, test, and clippy validation remain to be run after submission.
