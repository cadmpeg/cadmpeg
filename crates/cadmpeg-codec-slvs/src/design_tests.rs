// SPDX-License-Identifier: Apache-2.0
//! Clean-room synthetic tests for `SolveSpace` `.slvs` parametric groups,
//! sketches, verified constraints, styles, and honest pending-loss fallbacks.

use std::io::Cursor;

use cadmpeg_core::decode::{DecodeDepth, DecodePolicy};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve, SketchRelation};

use crate::loss::SlvsLossCode;
use crate::SlvsCodec;

fn decode_slvs(bytes: &[u8]) -> cadmpeg_ir::codec::DecodeResult {
    let codec = SlvsCodec;
    let options = DecodeOptions {
        demand: DecodeDepth::Design.into(),
        policy: DecodePolicy::service(),
        ..DecodeOptions::default()
    };
    codec
        .decode(&mut Cursor::new(bytes), &options)
        .expect("decode slvs")
}

#[test]
fn lowers_clean_sketch_constraint_and_style_without_pending_losses() {
    let mut out = b"\xb1\xb2\xb3SolveSpaceREVa\n\n".to_vec();
    out.extend_from_slice(
        br"Group.h.v=00000002
Group.type=5001
Group.order=1
Group.name=profile
Group.activeWorkplane.v=00010000
Group.visible=1
Group.suppress=0
Group.remap={
}
AddGroup

Param.h.v.=00010010
Param.val=10.0
AddParam

Param.h.v.=00010011
Param.val=-2.5
AddParam

Entity.h.v=00010001
Entity.type=2000
Entity.actPoint.x=0.0
Entity.actPoint.y=0.0
Entity.actPoint.z=0.0
AddEntity

Entity.h.v=00010020
Entity.type=3000
Entity.point[0].v=00010001
Entity.actNormal.w=1.0
AddEntity

Entity.h.v=00010000
Entity.type=10000
Entity.point[0].v=00010001
Entity.normal.v=00010020
AddEntity

Entity.h.v=00020001
Entity.type=2001
Entity.workplane.v=00010000
Entity.actPoint.x=0.0
Entity.actPoint.y=0.0
Entity.actPoint.z=0.0
AddEntity

Entity.h.v=00020002
Entity.type=2001
Entity.workplane.v=00010000
Entity.actPoint.x=10.0
Entity.actPoint.y=0.0
Entity.actPoint.z=0.0
AddEntity

Entity.h.v=00020003
Entity.type=2001
Entity.workplane.v=00010000
Entity.actPoint.x=0.0
Entity.actPoint.y=10.0
Entity.actPoint.z=0.0
AddEntity

Entity.h.v=00020010
Entity.type=11000
Entity.workplane.v=00010000
Entity.point[0].v=00020001
Entity.point[1].v=00020002
AddEntity

Entity.h.v=00020040
Entity.type=4000
Entity.workplane.v=00010000
Entity.actDistance=5.0
AddEntity

Entity.h.v=00020020
Entity.type=13000
Entity.workplane.v=00010000
Entity.point[0].v=00020001
Entity.normal.v=00010020
Entity.distance.v=00020040
AddEntity

Entity.h.v=00020030
Entity.type=14000
Entity.workplane.v=00010000
Entity.point[0].v=00020001
Entity.point[1].v=00020002
Entity.point[2].v=00020003
Entity.normal.v=00010020
AddEntity

Constraint.h.v=00000001
Constraint.type=30
Constraint.group.v=00000002
Constraint.workplane.v=00010000
Constraint.ptA.v=00020001
Constraint.ptB.v=00020002
Constraint.valA=10.0
AddConstraint

Style.h.v=00000100
Style.name=outline
Style.width=2.0
Style.color=00336699
Style.visible=1
Style.exportable=1
AddStyle
",
    );

    let report = decode_slvs(&out);
    let ir = report.ir();

    assert_eq!(ir.design.parameters.len(), 2);
    assert_eq!(ir.design.sketches.len(), 1);
    assert_eq!(ir.design.features.len(), 1);
    assert_eq!(ir.design.sketch_entities.len(), 6); // 3 points + line + circle + arc
    assert_eq!(ir.design.sketch_constraints.len(), 1);
    assert_eq!(ir.model.appearances.len(), 1);
    assert_eq!(ir.model.presentation_layers.len(), 1);

    assert!(ir.design.sketch_entities.iter().any(|e| matches!(
        e.definition,
        EntityDefinition::Free(PlanarCurve::Line { .. })
    )));
    assert!(ir.design.sketch_entities.iter().any(|e| matches!(
        e.definition,
        EntityDefinition::Free(PlanarCurve::Circle { .. })
    )));
    assert!(ir.design.sketch_entities.iter().any(|e| matches!(
        e.definition,
        EntityDefinition::Free(PlanarCurve::Arc { .. })
    )));
    assert!(matches!(
        &ir.design.sketch_constraints[0].relation,
        SketchRelation::Distance { value, .. }
            if matches!(value, cadmpeg_ir::design::dimension::Dimension::Literal(len) if (len.get() - 10.0).abs() < 1e-9)
    ));

    let app = &ir.model.appearances[0];
    assert_eq!(app.name.as_deref(), Some("outline"));
    let rgba = app.base_color.expect("base_color").to_rgba8();
    assert_eq!(rgba, [0x99, 0x66, 0x33, 255]);
    assert_eq!(ir.model.presentation_layers[0].name, "outline");
    assert_eq!(ir.model.presentation_layers[0].visible, Some(true));

    assert!(!report
        .report()
        .losses
        .iter()
        .any(|l| SlvsLossCode::DesignPending.matches(l)));
    assert!(!report
        .report()
        .losses
        .iter()
        .any(|l| SlvsLossCode::ConstraintsPending.matches(l)));
    assert!(!report
        .report()
        .losses
        .iter()
        .any(|l| SlvsLossCode::StylePending.matches(l)));
    assert!(!report
        .report()
        .losses
        .iter()
        .any(|l| SlvsLossCode::CurvePending.matches(l)));

    let validation = cadmpeg_check::validate::validate_neutral(ir).expect("validate neutral");
    assert!(
        validation.findings.is_empty(),
        "unexpected findings: {:?}",
        validation.findings
    );
}

#[test]
fn lowers_extrude_and_lathe_features_and_reports_unverified_records_honestly() {
    let mut out = b"\xb1\xb2\xb3SolveSpaceREVa\n\n".to_vec();
    out.extend_from_slice(
        br"Group.h.v=00000001
Group.type=5000
Group.name=#references
Group.visible=1
Group.suppress=0
AddGroup

Group.h.v=00000002
Group.type=5001
Group.name=sk
Group.activeWorkplane.v=00010000
Group.visible=1
Group.suppress=0
AddGroup

Group.h.v=00000003
Group.type=5100
Group.name=ext
Group.opA.v=00000002
Group.visible=1
Group.suppress=0
AddGroup

Group.h.v=00000004
Group.type=5101
Group.name=rev
Group.opA.v=00000002
Group.visible=1
Group.suppress=0
AddGroup

Group.h.v=00000005
Group.type=5200
Group.name=rot
Group.visible=1
Group.suppress=0
AddGroup

Group.h.v=00000006
Group.type=5201
Group.name=trans
Group.visible=1
Group.suppress=0
AddGroup

Entity.h.v=00010001
Entity.type=2000
AddEntity

Entity.h.v=00010020
Entity.type=3000
Entity.point[0].v=00010001
Entity.actNormal.w=1.0
AddEntity

Entity.h.v=00010000
Entity.type=10000
Entity.point[0].v=00010001
Entity.normal.v=00010020
AddEntity

Constraint.h.v=00000002
Constraint.type=40
Constraint.group.v=00000002
Constraint.entityA.v=00020010
AddConstraint

Style.h.v=00000101
Style.name=dashed
Style.width=1.5
Style.color=00ff0000
Style.visible=1
Style.stipplePattern=1
AddStyle
",
    );

    let report = decode_slvs(&out);
    let ir = report.ir();

    assert!(ir
        .design
        .features
        .iter()
        .any(|f| matches!(f.definition.operation, FeatureOperation::SpatialSketch(_))));
    assert!(ir
        .design
        .features
        .iter()
        .any(|f| matches!(f.definition.operation, FeatureOperation::Sketch(_))));
    assert!(ir
        .design
        .features
        .iter()
        .any(|f| matches!(f.definition.operation, FeatureOperation::Extrude(_))));
    assert!(ir
        .design
        .features
        .iter()
        .any(|f| matches!(f.definition.operation, FeatureOperation::Revolve(_))));

    assert!(report
        .report()
        .losses
        .iter()
        .any(|l| SlvsLossCode::DesignPending.matches(l)));
    assert!(report
        .report()
        .losses
        .iter()
        .any(|l| SlvsLossCode::ConstraintsPending.matches(l)));
    assert!(report
        .report()
        .losses
        .iter()
        .any(|l| SlvsLossCode::StylePending.matches(l)));

    let validation = cadmpeg_check::validate::validate_neutral(ir).expect("validate neutral");
    assert!(
        validation.findings.is_empty(),
        "unexpected findings: {:?}",
        validation.findings
    );
}
