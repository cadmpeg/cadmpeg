// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::loss::InventorLossCode;
use crate::test_support::test_fixtures::{
    empty_asm_history_kernel_stream, primary_envelope_fixture_with_kernel, EnvelopeDeclarations,
};
use crate::InventorCodec;

#[test]
fn empty_solved_partition_retains_the_carrier_and_reports_the_blocking_loss() {
    let kernel = empty_asm_history_kernel_stream();
    let bytes = primary_envelope_fixture_with_kernel(EnvelopeDeclarations::default(), &kernel);
    let (ir, report, fidelity) = InventorCodec
        .decode(&mut std::io::Cursor::new(bytes), &DecodeOptions::default())
        .expect("empty solved partition decodes")
        .into_parts();
    assert!(ir.geometry.bodies.is_empty());
    assert!(ir.geometry.faces.is_empty());
    assert!(ir.design.features.is_empty());
    assert!(!report.geometry_transferred());
    let losses: Vec<_> = report
        .losses
        .iter()
        .filter(|loss| loss.code == InventorLossCode::GeometryKernelCarrierNotTransferred.kind())
        .collect();
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].message,
        "the part has no bodies: its active kernel carrier holds no model records"
    );
    assert_eq!(losses[0].severity, cadmpeg_ir::report::Severity::Blocking);
    assert!(!fidelity.retained_records().is_empty());
    // The history chain of the carrier does not close: it is given up as a
    // part whose digest stands beside the retained carrier.
    assert_eq!(
        fidelity.unrepresented(),
        std::collections::BTreeSet::from([cadmpeg_core::decode::ArenaClass::Design])
    );
    let charges = report
        .losses
        .iter()
        .filter(|loss| loss.code == cadmpeg_ir::unknown::part::record_unreadable_kind())
        .collect::<Vec<_>>();
    assert_eq!(charges.len(), 1, "{charges:#?}");
    assert!(
        charges[0]
            .message
            .starts_with("part history-chain stream=\"RSeStorage/Bseg:expanded\" offset="),
        "{}",
        charges[0].message
    );
    assert!(charges[0].message.contains(
        InventorLossCode::KernelHistoryUnclosed
            .kind()
            .to_string()
            .as_str()
    ));
    let native = ir.native.namespace("inventor").expect("native carrier");
    let carriers = native
        .arena_as::<crate::native::ActiveCarrierRecord>("active_carrier")
        .expect("carrier arena");
    assert!(matches!(
        carriers.as_slice(),
        [crate::native::ActiveCarrierRecord::Selected { .. }]
    ));
    let validation =
        cadmpeg_ir::validate::validate_neutral_with_source_fidelity(&ir, &fidelity, report.losses)
            .expect("validate the empty model and its retained source");
    assert!(validation
        .findings
        .iter()
        .all(|finding| { finding.severity < cadmpeg_ir::report::Severity::Error }));
}

/// A pinned decode refuses a part whose kernel carrier it gave up, through
/// the `record.unreadable` of the carrier part; a default decode admits the
/// part, and the give-up is the one loss of the carrier. The part's stub links to the
/// `RSe` record that frames the carrier, which the document keeps.
#[test]
fn strict_decode_refuses_a_given_up_kernel_carrier() {
    let mut undeclared_width = b"ASM BinaryFile9".to_vec();
    undeclared_width.extend_from_slice(&[0_u8; 16]);
    let mut unsigned = b"NOT A KERNEL STREAM".to_vec();
    unsigned.extend_from_slice(&[0_u8; 16]);
    let frame = "inventor:rse:record#seg-0";
    for (kernel, kind) in [
        (undeclared_width, "kernel-carrier"),
        (unsigned, "rse-record"),
    ] {
        let bytes = primary_envelope_fixture_with_kernel(EnvelopeDeclarations::default(), &kernel);
        let decoded = InventorCodec
            .decode(
                &mut std::io::Cursor::new(bytes.clone()),
                &DecodeOptions::default(),
            )
            .expect("a default decode admits the given-up carrier");
        let losses = &decoded.report().losses;
        assert!(
            !losses
                .iter()
                .any(|loss| loss.code
                    == InventorLossCode::GeometryKernelCarrierNotTransferred.kind()),
            "{losses:#?}"
        );
        let unreadable = losses
            .iter()
            .filter(|loss| loss.code == cadmpeg_ir::unknown::part::record_unreadable_kind())
            .collect::<Vec<_>>();
        assert_eq!(unreadable.len(), 1, "{losses:#?}");
        assert_eq!(unreadable[0].severity, cadmpeg_ir::report::Severity::Error);
        let message = &unreadable[0].message;
        assert!(
            message.starts_with(&format!(
                "part {kind} stream=\"RSeStorage/Bseg:expanded\" offset="
            )),
            "{message}"
        );
        let unknowns = decoded
            .ir()
            .native_unknowns("inventor")
            .expect("native unknowns");
        let stub = unknowns
            .iter()
            .find(|record| message.contains(&format!(" record={}: ", record.id)))
            .expect("the charge names its part stub");
        assert_eq!(
            stub.links,
            [cadmpeg_ir::ids::Identity::try_from(frame.to_owned()).expect("frame id")]
        );
        assert!(!message
            .split_whitespace()
            .any(|token| token == frame || token.starts_with("inventor:kernel:carrier#")));

        let mut pinned = DecodeOptions::default();
        pinned.strictness.pinned = true;
        let Err(cadmpeg_ir::codec::DecodeFailure::StrictRejected { rejection }) =
            InventorCodec.decode(&mut std::io::Cursor::new(bytes), &pinned)
        else {
            panic!("a pinned decode refuses the given-up carrier part {kind}");
        };
        assert_eq!(
            rejection.loss().code,
            cadmpeg_ir::unknown::part::record_unreadable_kind()
        );
        assert_eq!(&rejection.loss().message, message);
    }
}
