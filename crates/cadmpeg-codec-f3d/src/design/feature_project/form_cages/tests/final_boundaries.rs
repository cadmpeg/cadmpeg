use super::super as form_cages;
use super::*;

#[test]
fn tracking_owner_survives_missing_or_impossible_member_count() {
    let mut local = Vec::new();
    push_marked(&mut local, 220);
    let mut typed = vec![1];
    typed.extend_from_slice(&220u64.to_le_bytes());
    typed.extend_from_slice(&36u32.to_le_bytes());
    typed.extend_from_slice(b"803DEC43-AEA6-42CC-B8D0-F593B5124BDD");
    typed.extend_from_slice(&[0, 0]);
    for (owner, expected) in [
        (
            local,
            FormNativeReferenceTarget::Local {
                target: cadmpeg_ir::ids::NativeId::mint(
                    "f3d:FusionAssetName[Active]/Design1/BulkStream.dat:design-record#220",
                )
                .unwrap(),
            },
        ),
        (
            typed,
            FormNativeReferenceTarget::Local {
                target: cadmpeg_ir::ids::NativeId::mint(
                    "f3d:FusionAssetName[Active]/Design1/BulkStream.dat:design-record#220",
                )
                .unwrap(),
            },
        ),
        (vec![0], FormNativeReferenceTarget::Null {}),
        (vec![2], FormNativeReferenceTarget::Unreadable {}),
    ] {
        for count in [None, Some(u32::MAX), Some(0)] {
            let mut bytes = indexed_frame(b"429", 226, 21);
            bytes.extend_from_slice(&owner);
            if let Some(count) = count {
                bytes.extend_from_slice(&count.to_le_bytes());
                bytes.extend_from_slice(&[0; 52]);
            }
            bytes.extend_from_slice(&indexed_frame(b"264", 226, 15));
            let scope = form_scope(220, vec![226]);
            let meta = form_meta(&[("E079B079-016A-43C2-ACC7-9627B32A8960", 0, &[226])]);
            let (inputs, losses) = crate::design::test_support::with_test_decode_context(|ctx| {
                let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
                let mut facts = form_cages::FormFacts {
                    inputs: FormInputs::default(),
                    observations: Vec::new(),
                    index: Default::default(),
                };
                let mut losses = Vec::new();
                facts.tracking(
                    ctx,
                    form_cages::FormSource {
                        bytes: &bytes,
                        records: &records,
                        scope: &scope,
                        cages: &[],
                        stream: "FusionAssetName[Active]/Design1/BulkStream.dat",
                    },
                    &FormRecordTypes::of(&meta),
                    &mut losses,
                )?;
                Ok::<_, cadmpeg_core::CodecError>((facts.inputs, losses))
            })
            .unwrap();
            let reference = inputs
                .reference_evidence
                .iter()
                .find(|reference| {
                    reference.role == FormReferenceRole::TrackingOwner && reference.ordinal == 0
                })
                .unwrap();
            assert_eq!(reference.target, expected);
            assert_eq!(
                reference.source.as_str(),
                "f3d:FusionAssetName[Active]/Design1/BulkStream.dat:design-record#226"
            );
            if !matches!(expected, FormNativeReferenceTarget::Unreadable {}) {
                let complete = count == Some(0);
                assert_eq!(inputs.lists.len(), usize::from(complete));
                assert_eq!(
                    losses.iter().any(
                        |loss| loss.code.local_code() == "feature.form-tracking-run-unresolved"
                    ),
                    !complete
                );
            }
        }
    }
}
