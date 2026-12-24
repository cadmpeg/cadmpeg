// SPDX-License-Identifier: Apache-2.0
//! Operands that name a sketch which the profile of their feature withholds
//! (`catia.md` §7.3.3).

use cadmpeg_test_support::EditableDecodeResult;

use super::{admit, built, input, limit, operation, picks, sketch, PROFILE, SKETCH, USER};
use crate::design_v11::tests::has_loss;
use crate::loss::CatiaLossCode;
use crate::test_support::test_feature_tree::{named_part, NamedEntity, Property};

/// A part whose body lists the sketch and `user`, and whose profile record
/// states the sketch with the identity of the body or with a different one.
fn stating(user: NamedEntity, same: bool, operands: Vec<NamedEntity>) -> EditableDecodeResult {
    let listed = 0x1000 + u32::from(SKETCH);
    let identity = if same { listed } else { listed ^ 1 };
    let mut records = vec![
        user,
        sketch()
            .roster("_FtrList", &[6, 40])
            .one("AbsoluteAxis", 41),
        NamedEntity::new(PROFILE, "Profile").member("ProfileList", SKETCH, identity),
        NamedEntity::new(6, "SolveManager"),
        NamedEntity::new(40, "2DLine")
            .property(
                "DataBloc",
                Property::Reals(vec![0.0, 0.0, 1.0, 0.0, 4.0, 1.0, -1.0]),
            )
            .property("ReportName", Property::Integers(vec![1, 0, 3])),
        NamedEntity::new(41, "SketchSupport").owned_by(SKETCH),
    ];
    records.extend(operands);
    let result = admit(&named_part(&[SKETCH, USER], records));
    assert_eq!(
        has_loss(&result, CatiaLossCode::DesignProfileIdentityMismatch, ""),
        !same
    );
    result
}

/// The records that select a line of the sketch, from the record `edge`.
fn sketch_edge(edge: u8) -> [NamedEntity; 3] {
    [
        NamedEntity::new(edge, "FeatureWIREREDGE").one("Label", edge + 1),
        NamedEntity::new(edge + 1, "BrpWire").one("_Support", edge + 2),
        NamedEntity::new(edge + 2, "ShortBrpLocation")
            .list("_SpecList", &[SKETCH])
            .property("_Label", Property::Octets(b"2(E,3)".to_vec())),
    ]
}

/// A revolve whose profile states another identity for its sketch than the
/// body takes no axis and no line of that sketch.
#[test]
fn a_revolve_takes_no_axis_of_a_sketch_that_its_profile_withholds() {
    let principal = |class| vec![NamedEntity::new(21, class).one("PlanarSupport", 41)];
    for class in ["Shaft", "Groove"] {
        for (direction, kind) in [
            (principal("2DAxis_HDirection"), "sketch_frame"),
            (principal("2DAxis_VDirection"), "sketch_frame"),
            (sketch_edge(21).to_vec(), "sketch_entity"),
        ] {
            for same in [true, false] {
                let mut operands = vec![NamedEntity::new(20, "Axis1").one("Direction", 21)];
                operands.extend(direction.clone());
                let revolve = NamedEntity::new(USER, class)
                    .one("Profile", PROFILE)
                    .one("Axis", 20);
                let result = stating(revolve, same, operands);
                let revolve = operation(result.ir(), USER);
                let pick = &revolve["axis"]["inputs"][0]["reference"]["value"]["picks"]["value"][0];
                let expected = if same { kind } else { "native" };
                assert_eq!(pick["target"]["kind"], expected, "{class} {kind}");
            }
        }
    }
}

/// An axis of a sketch that the profile does not withhold stays a pick.
#[test]
fn a_revolve_keeps_the_axis_of_another_sketch() {
    let shaft = NamedEntity::new(USER, "Shaft")
        .one("Profile", PROFILE)
        .one("Axis", 20);
    let result = stating(
        shaft,
        false,
        vec![
            NamedEntity::new(20, "Axis1").one("Direction", 21),
            NamedEntity::new(21, "2DAxis_VDirection").one("PlanarSupport", 23),
            NamedEntity::new(22, "PRTSketch").named("Sketch"),
            NamedEntity::new(23, "SketchSupport").owned_by(22),
        ],
    );
    let shaft = operation(result.ir(), USER);
    assert_eq!(built(&shaft["axis"]).1, ["sketch_frame 22"]);
    assert_eq!(picks(&shaft["profile"]), input(&["native"]));
}

/// The direction of a pad and the path of a rib follow the same rule, for the
/// whole sketch and for a part of it.
#[test]
fn a_sweep_takes_no_pick_of_a_sketch_that_its_profile_withholds() {
    let along = |entity| {
        vec![
            NamedEntity::new(20, "Axis1").one("Direction", entity),
            NamedEntity::new(24, "2DAxis_HDirection").one("PlanarSupport", 41),
        ]
    };
    for (selected, kind) in [(24, "sketch_frame"), (SKETCH, "sketch")] {
        for same in [true, false] {
            let pad = NamedEntity::new(USER, "Pad")
                .one("Profile", PROFILE)
                .one("Direction", 20);
            let result = stating(pad, same, along(selected));
            let direction = operation(result.ir(), USER)["direction"]["direction"].clone();
            let pick = &direction["inputs"][0]["reference"]["value"]["picks"]["value"][0];
            let expected = if same { kind } else { "native" };
            assert_eq!(pick["target"]["kind"], expected, "{kind}");
        }
    }
    for (selected, kind) in [(21, "sketch_entity"), (SKETCH, "sketch")] {
        for same in [true, false] {
            let rib = NamedEntity::new(USER, "Rib")
                .one("ExtendedProfile", PROFILE)
                .one("ExtendedCenterCurve", 20);
            let mut operands = vec![NamedEntity::new(20, "CenterCurve").one("Item", selected)];
            operands.extend(sketch_edge(21));
            let result = stating(rib, same, operands);
            let rib = operation(result.ir(), USER);
            let pick = &rib["path"]["picks"]["value"][0];
            let expected = if same { kind } else { "native" };
            assert_eq!(pick["target"]["kind"], expected, "{kind}");
        }
    }
}

/// The limit of a pad that selects the sketch, or its plane, is native. It
/// names the sketch as its owner where the profile does not withhold it.
#[test]
fn a_limit_names_no_sketch_that_the_profile_withholds() {
    for selected in [SKETCH, 41] {
        for same in [true, false] {
            let pad = NamedEntity::new(USER, "Pad")
                .one("Profile", PROFILE)
                .one("EndLimit", 10);
            let mut end = limit(10, 12.5, 4);
            end[0] = end[0].clone().one("Init", selected);
            let result = stating(pad, same, end.to_vec());
            let end = operation(result.ir(), USER)["span"]["end"].clone();
            assert_eq!(end["kind"], "to_geometry", "{end}");
            let target = &end["value"]["target"]["picks"]["value"][0]["target"];
            assert_eq!(target["kind"], "native", "{end}");
            assert_eq!(target["value"]["within"].is_null(), !same, "{end}");
        }
    }
}
