// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::expr::{Expression, Neutral, Node};
use cadmpeg_ir::design::units::UnitSymbol;
use cadmpeg_ir::report::export::WritePath;

use super::tests::{decode, refused};
use crate::test_support::test_container::{splice_outer_body, tetrahedron_topology_catpart};
use crate::test_support::test_feature_tree::{named_part, NamedEntity, Stored};
use crate::CatiaCodec;

fn part(class: &'static str) -> Vec<u8> {
    let mut file = tetrahedron_topology_catpart();
    let mut records = vec![
        NamedEntity::new(5, class)
            .flags(8)
            .one("Profile", 9)
            .one("EndLimit", 10)
            .one("StartLimit", 13),
        NamedEntity::new(8, "PRTSketch").named("Sketch").owned_by(9),
        NamedEntity::new(9, "Profile").list("ProfileList", &[8]),
    ];
    for (id, value) in [(10, 20.0), (13, 2.0)] {
        records.extend([
            NamedEntity::new(id, "Limit")
                .owned_by(5)
                .one("Length", id + 1)
                .one("Type", id + 2),
            NamedEntity::new(id + 1, "LENGTH")
                .named("Length")
                .owned_by(id)
                .stores(Stored::Real(value)),
            NamedEntity::new(id + 2, "PrismLimitType").stores(Stored::Integer(0)),
        ]);
    }
    splice_outer_body(&mut file, named_part(&[5], records));
    file
}

#[test]
fn patch_updates_one_limit_and_invalidates_the_existing_result() {
    for class in ["Pad", "Pocket"] {
        let src = part(class);
        let (mut ir, _, fidelity) = decode(&src).into_parts();
        let parameter = ir
            .design
            .parameters
            .iter()
            .find(|p| super::patch::literal(p) == Some(20.0))
            .unwrap()
            .id
            .clone();
        let expression =
            Expression::Neutral(Neutral(Node::literal(35.0, UnitSymbol::Mm.into()).unwrap()));
        assert!(cadmpeg_lower::edits::replay_expressions(
            &mut ir,
            vec![(parameter.clone(), expression)]
        )
        .unwrap()
        .is_empty());
        let mut output = Vec::new();
        let report = CatiaCodec
            .plan(EncodeInput::new(&ir, Some(&fidelity)))
            .unwrap()
            .write_to(&mut output)
            .unwrap();
        assert!(matches!(report.write_path(), WritePath::Patched { .. }));
        assert!(ir
            .design
            .features
            .iter()
            .any(|feature| feature.unstated.is_some()));
        assert!(!report
            .losses
            .iter()
            .any(|loss| loss.code.local_code() == "value.unwritable"));
        assert_eq!(src.len(), output.len());
        let reread = decode(&output);
        let changed = reread
            .ir()
            .design
            .parameters
            .iter()
            .find(|p| p.id == parameter)
            .unwrap();
        assert_eq!(super::patch::literal(changed), Some(35.0));
        assert!(reread
            .ir()
            .design
            .parameters
            .iter()
            .any(|p| super::patch::literal(p) == Some(2.0)));
        assert!(reread
            .ir()
            .design
            .scopes
            .iter()
            .flat_map(|s| &s.current)
            .any(|state| state.status == EvaluationStatus::Stale));
        ir.geometry = cadmpeg_ir::brep::Topology::default();
        refused(EncodeInput::new(&ir, Some(&fidelity)));
    }
}
