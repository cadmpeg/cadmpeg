# Verdict

ready for draft; test and clippy gates remain pending.

# Gate results

- `buildq run cadmpeg /var/home/ray/builds/worktrees/ab-cm-894-fillet-producer -- cargo test -q -p cadmpeg-codec-onshape`: queued as 1796714364.564303-0e6acf3f, with 75 jobs waiting. No EXIT or test result received.
- `buildq run cadmpeg /var/home/ray/builds/worktrees/ab-cm-894-fillet-producer -- cargo clippy -q -p cadmpeg-codec-onshape --all-targets -- -D warnings`: refused, exit 2. The worktree already has two jobs waiting; the per-worktree queue limit is two.
- `git diff --check`: passed.
- Direct rustfmt attempt: executable unavailable. Formatting remains to be checked in CI.

The lane instructions require completion without waiting for a queued slot. No cargo command ran outside buildq. Both requested gates must pass before merge.

# Findings and fixes

1. The feature change accepted every earlier body producer, including a query with an explicit non-CREATION history type. This weakened the existing contradiction check. Restricted the new assumption to queries with no historyType field. CREATION retains its existing creator rule. Other explicit history types must agree with the rollback producer.
2. Added a synthetic negative test for MODIFICATION with an earlier body producer, in both outer and compact query forms. It requires history.not-supported and excludes history.producer-assumed.
3. The existing feature commit already adds OnshapeLossCode::ProducerAssumed, with contract history.producer-assumed. It emits one loss per accepted feature that follows an earlier untyped producer. No public-documentation claim is required.
4. The existing synthetic tests use test_support fixture, edit, and members helpers. They cover a block, a tangent-propagating first fillet, a second fillet, and a chamfer on changed edges. They require typed design operations, no history.not-supported, and two producer-assumed losses. Existing creation and unrelated-producer controls remain.
5. Corrected the specification and open question to distinguish absent historyType from an explicit non-CREATION type. docs/formats/onshape.md now states the acceptance rule and loss. ONSHAPE-033 retains the unknown query meaning and its assumed reading.

Tests have not established the assertions in this review. The review used repository code and synthetic test definitions only. RESULT.md was present before this review and was left unchanged.

# Draft PR

Title: onshape: preserve typed producer checks when following rollback producers

## Summary

Follow the rollback producer when a selection names an earlier body feature and has no historyType. Keep both feature dependencies and charge history.producer-assumed. Retain refusal for contradicting typed revision producers.

Synthetic tests cover tangent fillets followed by a second fillet and a chamfer, outer and compact queries, and contradicting typed producers. The crate test is queued. Clippy submission was refused by the queue limit. Both gates remain required.

## Breaking change

## Checklist

- [ ] Signed off: I certify this PR under the [Developer Certificate of Origin](https://developercertificate.org/). See [CONTRIBUTING.md](CONTRIBUTING.md).

## Provenance declaration (decoder or format-spec changes only)

I derived this contribution solely by analyzing CAD files I am legally entitled to possess and from publicly available information. I did not use vendor SDKs, decompiled binaries, confidential or NDA-covered material, or any source listed as forbidden in LEGAL.md.
