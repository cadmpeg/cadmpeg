// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::examples::unit_cube;
use cadmpeg_ir::CadIr;

#[test]
fn a_triangle_group_binding_names_a_group_of_its_tessellation() {
    use crate::validate::validate_neutral;
    use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
    use cadmpeg_ir::ids::AppearanceId;
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::report::check::Check;
    use cadmpeg_ir::tessellation::{Tessellation, TessellationMesh, TessellationTriangleGroup};

    let mut ir = unit_cube().expect("valid unit cube fixture");
    let mesh = Tessellation::new(
        "synthetic:test:tessellation#0"
            .try_into()
            .expect("valid identity"),
        TessellationMesh::List {
            vertices: vec![
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(1.0, 0.0, 0.0),
                Point3::new(1.0, 1.0, 0.0),
                Point3::new(0.0, 1.0, 0.0),
            ],
            triangles: vec![[0, 1, 2], [0, 2, 3]],
        },
        Vec::new(),
    )
    .unwrap()
    .with_triangle_groups(vec![
        TessellationTriangleGroup::new(Some("/Mesh/Front".into()), vec![0]),
        TessellationTriangleGroup::new(None, vec![1]),
    ])
    .unwrap();
    let tessellation = mesh.id.clone();
    ir.model.tessellations.push(mesh);
    let appearance = AppearanceId::mint("synthetic:test:appearance#paint").expect("valid identity");
    ir.model.appearances.push(Appearance {
        id: appearance.clone(),
        name: Some("Paint".into()),
        asset_guid: None,
        library_id: None,
        visual_guid: None,
        physical_token: None,
        schema: None,
        category: None,
        base_color: None,
        properties: std::collections::BTreeMap::new(),
        textures: Vec::new(),
    });
    let binding = |group: &str| AppearanceBinding {
        id: "synthetic:test:appearance-binding#group"
            .try_into()
            .expect("valid identity"),
        target: AppearanceTarget::TriangleGroup {
            tessellation: tessellation.clone(),
            group: group.to_owned(),
        }
        .into(),
        appearance: appearance.clone(),
        precedence: None,
        source_entity_id: None,
        visible: None,
        channels: std::collections::BTreeMap::new(),
        native_ref: None,
    };
    ir.model.appearance_bindings.push(binding("/Mesh/Front"));
    let json = ir.to_canonical_json().unwrap();
    let decoded = CadIr::from_json(&json).unwrap();
    assert_eq!(
        decoded.model.appearance_bindings,
        ir.model.appearance_bindings
    );
    let report = validate_neutral(&ir).expect("validate");
    assert!(
        !report
            .findings
            .iter()
            .any(|finding| finding.check == Check::ReferentialIntegrity),
        "{:?}",
        report.findings
    );
    ir.model.appearance_bindings[0] = binding("/Mesh/Back");
    let report = validate_neutral(&ir).expect("validate");
    assert!(report
        .findings
        .iter()
        .any(|finding| finding.check == Check::ReferentialIntegrity));
}
