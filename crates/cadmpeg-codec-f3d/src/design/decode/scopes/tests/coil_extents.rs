// SPDX-License-Identifier: Apache-2.0
//! The extent that the parameters of a Coil scope select.

use super::super::coil::bind_coil_extent_from_parameters;
use crate::design::test_support::parameter_owner_wire;
use crate::test_support::extrusion::parameter;
use cadmpeg_f3d_native::records::feature::coil::DesignCoilExtent;
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::parameters::{DesignParameterOwner, DesignParameterOwnerWire};

const STREAM: &str = "f3d:Design/BulkStream.dat";
const SCOPE: u32 = 90;

fn extent(kinds: &[&str]) -> Option<DesignCoilExtent> {
    let mut parameters = Vec::new();
    let mut owners = Vec::new();
    for (ordinal, kind) in kinds.iter().enumerate() {
        let record = 100 + 2 * u32::try_from(ordinal).unwrap();
        let mut parameter = parameter(record + 1, kind, "mm", 1.0);
        parameter.id = format!("{STREAM}:parameter#{record}");
        parameters.push(parameter);
        owners.push(
            DesignParameterOwner::try_from(DesignParameterOwnerWire {
                local_ordinal: u32::try_from(ordinal).unwrap(),
                parameter_record_index: record + 1,
                ..parameter_owner_wire(STREAM, SCOPE, record)
            })
            .unwrap(),
        );
    }
    let mut scope = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:scope#90",
        DesignFeatureKind::CoilPrimitive,
        SCOPE,
    )
    .unwrap();
    bind_coil_extent_from_parameters(&mut scope, &parameters, &owners);
    scope.coil_extent()
}

#[test]
fn the_kinds_of_the_owned_parameters_select_the_extent_in_any_order() {
    for (kinds, expected) in [
        (
            &[
                "Diameter",
                "SectionSize",
                "TaperAngle",
                "Revolutions",
                "Height",
            ][..],
            DesignCoilExtent::RevolutionsHeight,
        ),
        (
            &[
                "Height",
                "Revolutions",
                "TaperAngle",
                "Diameter",
                "SectionSize",
            ],
            DesignCoilExtent::RevolutionsHeight,
        ),
        (
            &[
                "Revolutions",
                "Diameter",
                "Pitch",
                "SectionSize",
                "TaperAngle",
            ],
            DesignCoilExtent::RevolutionsPitch,
        ),
        (
            &["SectionSize", "Diameter", "TaperAngle", "Pitch", "Height"],
            DesignCoilExtent::HeightPitch,
        ),
        (
            &["Pitch", "Revolutions", "SectionSize", "Diameter"],
            DesignCoilExtent::Spiral,
        ),
    ] {
        assert_eq!(extent(kinds), Some(expected), "{kinds:?}");
    }
}

#[test]
fn an_incomplete_or_repeated_kind_selects_no_extent() {
    for kinds in [
        &["Diameter", "SectionSize", "TaperAngle", "Height"][..],
        &["Diameter", "SectionSize", "Height", "Height", "Revolutions"],
        &[
            "Diameter",
            "SectionSize",
            "TaperAngle",
            "Height",
            "Pitch",
            "Revolutions",
        ],
    ] {
        assert_eq!(extent(kinds), None, "{kinds:?}");
    }
}
