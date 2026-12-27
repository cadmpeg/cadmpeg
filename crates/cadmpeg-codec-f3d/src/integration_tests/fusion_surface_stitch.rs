// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion API saves of a Stitch that joins its input surfaces into one body.

use std::collections::BTreeSet;

use cadmpeg_ir::topology::BodyKind;

use crate::test_support::design_facts::{
    bodies_after, feature, operation, picks, resolved_bodies, rows, wire,
};

fn check_stitch(bytes: &'static [u8], makers: &[&str], kind: BodyKind) {
    let result = super::corpus_decode(bytes);
    let validation = cadmpeg_check::validate::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    let [body] = result.ir().geometry.bodies.as_slice() else {
        panic!("one body: {}", result.ir().geometry.bodies.len());
    };
    assert_eq!(body.kind, kind);

    let ir = wire(result.ir());
    let mut inputs = BTreeSet::new();
    for (before, maker) in makers.iter().enumerate() {
        assert_eq!(inputs.len(), before, "{maker}");
        inputs = bodies_after(&ir, feature(&ir, maker));
    }
    assert_eq!(inputs.len(), makers.len());
    let stitch = feature(&ir, "SurfaceStitch1");
    assert_eq!(
        bodies_after(&ir, stitch),
        BTreeSet::from([body.id.as_str().to_owned()])
    );

    let elements = &operation(stitch, "knit")["elements"];
    assert_eq!(picks(elements).len(), makers.len());
    let selected: BTreeSet<_> = picks(elements)
        .iter()
        .flat_map(|pick| rows(&pick["resolved"]))
        .map(|entity| {
            assert_eq!(entity["kind"], "body");
            entity["value"].as_str().expect("body id").to_owned()
        })
        .collect();
    assert_eq!(selected, inputs);

    let reports = |code: &str| {
        let losses = &result.report().losses;
        losses.iter().any(|loss| loss.code.local_code() == code)
    };
    assert!(reports("design.history-only-body-omitted"));
    assert!(!reports("design.consumed-body-end-assumed"));
}

#[test]
fn a_stitch_of_surfaces_in_two_components_leaves_one_body() {
    let result = super::corpus_decode(include_bytes!(
        "../../../../corpus/f3d/stitch_two_components.f3d"
    ));
    let validation = cadmpeg_check::validate::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    let [body] = result.ir().geometry.bodies.as_slice() else {
        panic!("one body: {}", result.ir().geometry.bodies.len());
    };
    assert_eq!(body.kind, BodyKind::Sheet);
    let native = crate::test_support::native_fixture::f3d_native(result.ir());
    let mut history_only: Vec<_> = native
        .design_body_bindings
        .iter()
        .map(|binding| binding.history_only)
        .collect();
    history_only.sort_unstable();
    assert_eq!(history_only, [false, true, true]);
    // The surfaces of the two components, which the stitch consumes.
    let consumed = native
        .design_body_bindings
        .iter()
        .filter(|binding| binding.history_only)
        .map(|binding| binding.blob_name().strip_prefix("BREP.").unwrap())
        .collect::<BTreeSet<_>>();
    assert_eq!(consumed.len(), 2);
    let ir = wire(result.ir());
    let stitch = feature(&ir, "SurfaceStitch1");
    let selected = resolved_bodies(&operation(stitch, "knit")["elements"]);
    let streams = selected
        .iter()
        .map(|body| crate::history::brep_source::entity_brep_source(body).unwrap())
        .collect::<BTreeSet<_>>();
    assert_eq!(selected.len(), 2);
    assert_eq!(streams, consumed);
    let inputs = rows(&ir["design"]["features"])
        .iter()
        .filter(|maker| maker["name"] == "Extrude1")
        .flat_map(|maker| bodies_after(&ir, maker))
        .collect::<BTreeSet<_>>();
    assert_eq!(selected.into_iter().collect::<BTreeSet<_>>(), inputs);
    for code in [
        "design.consumed-body-end-assumed",
        "history.state-body-consumer-unresolved",
        "geometry.brep-blob-undecoded",
    ] {
        let losses = &result.report().losses;
        assert!(
            !losses.iter().any(|loss| loss.code.local_code() == code),
            "{code}"
        );
    }
}

#[test]
fn a_stitch_that_closes_its_surfaces_leaves_one_solid_body() {
    check_stitch(
        include_bytes!("../../../../corpus/f3d/stitch_closed_box.f3d"),
        &["Extrude1", "SurfacePatch1", "SurfacePatch2"],
        BodyKind::Solid,
    );
}
