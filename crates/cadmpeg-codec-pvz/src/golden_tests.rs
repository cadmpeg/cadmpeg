// SPDX-License-Identifier: Apache-2.0
//! Golden inspect and decode snapshots over code-built packages.
//!
//! Inputs come from [`crate::test_support`] builders. Shared harness:
//! [`cadmpeg_test_support::golden`]. `UPDATE_GOLDEN=1` rewrites goldens only.

use cadmpeg_test_support::golden::{decode_snapshot, inspect_snapshot, Branch, Harness};
use cadmpeg_test_support::zip_fixture::stored_archive;

use crate::test_support::solids::{
    cone_stream, cylinder_stream, holed_block, polyhedron_stream, PlanarCarrier,
};
use crate::test_support::{
    assembly, assembly_structure, bracket_member, cube_package, exact_assembly, solid_package,
};
use crate::PvzCodec;

const REGENERATE: &str = "UPDATE_GOLDEN=1 cargo test -p cadmpeg-codec-pvz golden";

fn harness() -> Harness {
    Harness::new(env!("CARGO_MANIFEST_DIR"), "pvz", REGENERATE)
}

fn branches() -> [Branch; 2] {
    [
        Branch::named("inspect", |bytes| inspect_snapshot(&PvzCodec, bytes)),
        Branch::named("decode", |bytes| decode_snapshot(&PvzCodec, bytes)),
    ]
}

/// A package whose structure member is the XML form of a two-component
/// assembly (§3.14).
fn xml_package() -> Vec<u8> {
    let structure = br#"<PV_FILE type="PVS" version="0302">
<section_index><internal_section type="2"/><internal_section type="3"/></section_index>
<section_structure>
  <component name="TOP.ASM">
    <component_instance index="1" translation="0.1,0,0" orientation="0,1,0,-1,0,0,0,0,1" id="1"/>
  </component>
  <component name="BRACKET.PRT">
    <shape_source file_name="bracket.ol" bbox="0,0,0,0.01,0.01,0.01"/>
  </component>
</section_structure>
<section_properties>
  <property_component_ref><property name="Source_file_name" value="top.asm"/></property_component_ref>
</section_properties>
</PV_FILE>"#;
    stored_archive(&[("model.pvs", structure), ("bracket.ol", &bracket_member())])
}

fn inputs() -> Vec<(String, Vec<u8>)> {
    let mut inputs: Vec<(String, Vec<u8>)> = ["0301", "0302", "0303", "0304", "0305"]
        .into_iter()
        .map(|digits| {
            (
                format!("assembly_pvs_{digits}"),
                assembly(&format!("PV-PVS{digits}")),
            )
        })
        .collect();
    inputs.push(("xml_structure".to_owned(), xml_package()));
    inputs.push(("exact_cubes".to_owned(), exact_assembly()));
    inputs.push((
        "structure_without_geometry".to_owned(),
        stored_archive(&[("model.pvs", &assembly_structure("PV-PVS0304"))]),
    ));
    inputs.extend([
        (
            "exact_cylinder".to_owned(),
            solid_package(cylinder_stream()),
        ),
        ("exact_cone_apex".to_owned(), solid_package(cone_stream())),
        (
            "exact_bspline_face".to_owned(),
            cube_package(1, PlanarCarrier::RationalBspline),
        ),
        (
            "exact_secondary_pcurves".to_owned(),
            cube_package(1, PlanarCarrier::SecondaryPcurves),
        ),
        (
            "exact_holed_block".to_owned(),
            solid_package(polyhedron_stream(&holed_block())),
        ),
    ]);
    inputs
}

#[test]
fn golden_snapshots_hold() {
    harness().check_inputs(&inputs(), &branches());
}

#[test]
fn golden_output_is_deterministic() {
    harness().check_determinism_inputs(&inputs(), &branches());
}
