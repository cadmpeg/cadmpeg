// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::dressup::{FilletSet, FilletSize};
use cadmpeg_ir::design::selection::Picks;
use cadmpeg_ir::features::edge_treatments::{FilletGroup, RadiusSpec};
use cadmpeg_ir::features::selections::{EdgeSelection, NonEmptyMembers};
use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation as OldOperation};
use cadmpeg_ir::scalar::PositiveLength;

use super::{part_with_history, timeline_feature, typed_timeline};

#[test]
fn a_fillet_states_its_radius_and_native_edges() {
    let mut ir = part_with_history(
        br#"<Keywords Name="Part"><Fillet Name="Fillet1" id="9"><Dimension Name="Radius">2mm</Dimension></Fillet></Keywords>"#,
        &[("moFillet_c", "Fillet1", 9)],
    );
    let native = crate::test_support::native::load_under(
        ir.native.namespace("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let feature = ir
        .model
        .features
        .iter_mut()
        .find(|feature| feature.name.as_deref() == Some("Fillet1"))
        .unwrap();
    feature.evaluation.edit(|definition, _| {
        *definition = FeatureDefinition::Operation(OldOperation::Fillet {
            groups: NonEmptyMembers::one(FilletGroup {
                edges: EdgeSelection::Native("edge selection".into()),
                radius: RadiusSpec::Constant {
                    radius: PositiveLength::new(2.0).unwrap(),
                },
                tangency_weight: None,
            }),
        });
    });
    let (timeline, entries, typed) = typed_timeline(&ir, &native);
    let feature = timeline_feature(&timeline, "Fillet1");
    let FeatureOperation::Fillet(fillet) = &feature.definition.operation else {
        panic!("expected fillet")
    };
    let [FilletSet::Edges { edges, section, .. }] = fillet.sets.as_slice() else {
        panic!("expected edge set")
    };
    assert!(matches!(edges.picks, Picks::Unread));
    assert!(edges.native.is_some());
    let parameter = entries.owned(&feature.id, "Radius").unwrap();
    assert_eq!(
        section.size,
        Some(FilletSize::Radius(Dimension::Parameter(parameter.clone())))
    );
    assert_eq!(
        typed.bound.get(parameter),
        Some(&cadmpeg_ir::design::units::Quantity::LENGTH)
    );
}
