# Verdict

needs-owner-decision

The test change is supported by the existing decoder contract. Integration and gates remain incomplete.

# Scope and integration

Reviewed the current branch against the local origin/main reference fab43a4239. The branch adds two integration tests in crates/cadmpeg-codec-onshape/src/integration_tests/derived.rs. No decoder or format specification changes are present.

Fetch, merge, and commits were not run. The lane rules prohibit writes to Git metadata and require changes to stay unstaged. The four other worktrees were not changed: the lane rules permit writes only in the assigned worktree and buildq spool. The supplied CLAUDE.md in this worktree and AGENTS.md instructions were applied. The external checkout was not read because the lane rules prohibit searches outside this worktree.

# Review findings

The expectations follow reader.rs and loss.rs, not test output. The historical-name path reports one HistoricalPartName loss for the sole created named body when no current body matches it. Report::push_coded appends the feature subject. The wire code is onshape/history.intermediate-part-name-untransferred. The unchanged synthetic derived fixture exercises the current-body match and must have no such loss.

The preceding test already checks that a consumed name is reported. The additions check the exact code, loss count, subject suffix, and matching-body exclusion. These are distinct assertions. The new tests use the synthetic fixture and change only the final rollback body ID. They introduce no drop path or production behavior change. No unsupported format rule or open-item closure is proposed. Public Onshape source citations are not required for this test-only change.

No code correction was required by static review. No pass result is inferred from that review.

# Gates

- git diff --check: passed.
- buildq run cadmpeg /var/home/ray/builds/worktrees/ab-cm-test-intermediate-name -- cargo test -q -p cadmpeg-codec-onshape: queued as job 1796711564.791925-2d8ff002; 70 jobs were waiting. No test result is available.
- buildq run cadmpeg /var/home/ray/builds/worktrees/ab-cm-test-intermediate-name -- cargo clippy -q -p cadmpeg-codec-onshape --all-targets -- -D warnings: refused with exit 2 because this worktree already has two waiting jobs. No clippy result is available.

Run both gates after integration with current main. No queued job owned by another lane was changed.

# Draft PR title

onshape: test the intermediate part name loss code

# Draft PR body

## Summary

Add two integration tests for the historical part-name loss contract. Check that an unmatched intermediate body name reports exactly one onshape/history.intermediate-part-name-untransferred loss with its feature subject. Check that a name with a current body match does not report this loss.

The expectations follow the HistoricalPartName branch in reader.rs, the code mapping in loss.rs, and the subject format in Report::push_coded. Both tests use the synthetic derived fixture. No decoder behavior changes.

Validation: git diff --check passed. The codec test job is queued. The clippy submission was refused because the worktree queue limit was reached. Merge with current main and complete both gates before approval.

## Breaking change

## Checklist

- [ ] Signed off: I certify this PR under the [Developer Certificate of Origin](https://developercertificate.org/). See [CONTRIBUTING.md](../CONTRIBUTING.md).
