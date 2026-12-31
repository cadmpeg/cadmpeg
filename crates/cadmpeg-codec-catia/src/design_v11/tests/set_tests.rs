// SPDX-License-Identifier: Apache-2.0
//! Which history sets are bodies, and the order of their members.

use super::{
    assert_design_survives_cadir, container, decode, design_findings, has_loss, member,
    named_stream, outer_container_catpart, CatiaLossCode, Container, DecodeOptions, NamedEntity,
};

#[test]
fn a_set_that_lists_one_feature_of_a_solid_is_a_body() {
    for (class, body) in [
        ("RectPattern", true),
        ("MultiPad", true),
        ("CATSmd_Wall", true),
        ("Mirror", true),
        ("GSMLoft", false),
        ("GSMPlane", false),
    ] {
        let result = decode(
            outer_container_catpart(&named_stream(&[
                NamedEntity::new(2, "MechanicalPart")
                    .named("Part1")
                    .list("_FtrList", &[4, 3, 6])
                    .one("CurrentFeature", 3)
                    .one("MainTool", 3)
                    .list("_ReferencePlanes", &[4]),
                NamedEntity::new(3, "HybridBody")
                    .flags(0x08)
                    .list("_FtrList", &[5]),
                NamedEntity::new(4, "GSMPlane").named("zx-plane"),
                NamedEntity::new(5, "Pad").flags(0x08),
                NamedEntity::new(6, "HybridBody")
                    .flags(0x08)
                    .list("_FtrList", &[7]),
                NamedEntity::new(7, class).flags(0x08),
            ]))
            .0,
            &DecodeOptions::default(),
        );
        assert_eq!(
            matches!(
                container(result.ir(), "catia:outer:container", 6),
                Container::Ordered { .. }
            ),
            body,
            "{class}"
        );
        assert_eq!(
            has_loss(&result, CatiaLossCode::DesignSetKindUnread, ""),
            !body,
            "{class}"
        );
        assert_eq!(design_findings(&result), Vec::<String>::new());
    }
}

#[test]
fn an_ordered_set_in_a_body_keeps_its_place_between_the_features() {
    let result = decode(
        outer_container_catpart(&named_stream(&[
            NamedEntity::new(2, "MechanicalPart")
                .named("Part1")
                .list("_FtrList", &[4, 3])
                .one("CurrentFeature", 3)
                .one("MainTool", 3)
                .list("_ReferencePlanes", &[4]),
            NamedEntity::new(3, "HybridBody")
                .flags(0x08)
                .list("_FtrList", &[5, 6, 8]),
            NamedEntity::new(4, "GSMPlane").named("zx-plane"),
            NamedEntity::new(5, "Pad").flags(0x08),
            NamedEntity::new(6, "HybridBody")
                .flags(0x08)
                .list("_FtrList", &[7]),
            NamedEntity::new(7, "GSMPlane").flags(0x08),
            NamedEntity::new(8, "Pad").flags(0x08),
        ]))
        .0,
        &DecodeOptions::default(),
    );
    let ir = result.ir();
    let Container::Ordered { members, .. } = container(ir, "catia:outer:container", 3) else {
        panic!("the body is ordered");
    };
    assert_eq!(
        members.iter().map(member).collect::<Vec<_>>(),
        [("feature", 5), ("container", 6), ("feature", 8)]
    );
    assert_eq!(design_findings(&result), Vec::<String>::new());
    assert_design_survives_cadir(ir);
}
