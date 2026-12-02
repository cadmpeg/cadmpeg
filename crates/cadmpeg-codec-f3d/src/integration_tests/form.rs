#[test]
fn form_cage_program_failures_keep_the_feature_and_charge_the_native_parser_loss() {
    for (valid, program) in [
        (true, crate::test_support::zip_fixture::generated_form_tsm()),
        (false, b"invalid synthetic cage program".to_vec()),
    ] {
        let bytes = crate::test_support::zip_fixture::f3d_with_form_body_resource(&program);
        let decoded = super::decode(bytes);
        let native = crate::test_support::native_fixture::f3d_native(decoded.ir());
        let scope = native
            .design_parameter_scopes
            .iter()
            .find(|scope| scope.kind() == crate::records::feature::scope::DesignFeatureKind::Form)
            .unwrap();
        assert_eq!(scope.form_cages.len(), usize::from(valid));
        assert_eq!(decoded.ir().geometry.subds.len(), usize::from(valid));
        assert_eq!(
            decoded
                .report()
                .losses
                .iter()
                .any(crate::test_support::tspline_cage_given_up),
            !valid
        );
    }
}

#[test]
fn f3z_form_cages_survive_shared_and_distinct_occurrences() {
    use crate::test_support::assembly_fixture::{
        f3d_with_reference_table_and_identity_xrefs, f3z_archive, redirections_json, XREF_ROLE,
    };
    const SECOND_ROLE: &str = "12345678-1234-4234-8234-123456789abc";
    let program = crate::test_support::zip_fixture::generated_form_tsm();
    let probe = super::decode(
        crate::test_support::zip_fixture::f3d_with_partial_form_body_resource_aliases(
            &program,
            "literal:probe",
        ),
    );
    let collision = probe
        .ir()
        .native
        .namespace("f3d")
        .unwrap()
        .arenas()
        .values()
        .flatten()
        .map(cadmpeg_ir::NativeRecord::id)
        .filter(|id| id.starts_with("f3d:"))
        .min_by_key(|id| id.len())
        .unwrap()
        .to_owned();
    assert!(
        collision.len() <= 64,
        "shortest native ID is {} bytes",
        collision.len()
    );
    let child = crate::test_support::zip_fixture::f3d_with_partial_form_body_resource_aliases(
        &program, &collision,
    );
    let unmerged = super::decode(child.clone());
    assert!(unmerged
        .ir()
        .native
        .namespace("f3d")
        .unwrap()
        .arenas()
        .values()
        .flatten()
        .any(|record| record.id() == collision));
    let redirections = redirections_json(
        "root.f3d",
        &[("child-a.f3d", XREF_ROLE), ("child-b.f3d", SECOND_ROLE)],
    );
    let root = f3d_with_reference_table_and_identity_xrefs(
        "assembly-design",
        "root.f3d",
        &[
            ("child-a.f3d", XREF_ROLE),
            ("child-a.f3d", XREF_ROLE),
            ("child-b.f3d", SECOND_ROLE),
        ],
        redirections.as_bytes(),
    );
    let decoded = super::decode(f3z_archive(
        "root.f3d",
        &[
            ("root.f3d", &root),
            ("child-a.f3d", &child),
            ("child-b.f3d", &child),
        ],
    ));
    let source_native = crate::test_support::native_fixture::f3d_native(unmerged.ir());
    let source_scope = source_native
        .design_parameter_scopes
        .iter()
        .find(|scope| scope.kind_name() == "Form")
        .expect("source Form scope");
    let form = crate::test_support::zip_fixture::with_scan(&child, |scan| {
        crate::test_support::with_decode_context(|ctx| {
            crate::design::feature_project::form_cages::FormProjection::new(scan)
                .read(
                    ctx,
                    source_scope,
                    &source_native.design_parameter_scopes,
                    &unmerged.ir().geometry.subds,
                    &mut Vec::new(),
                )
                .unwrap()
                .expect("source Form")
        })
    });
    assert_eq!(form.committed_cages().count(), 2);
    let native = crate::test_support::native_fixture::f3d_native(decoded.ir());
    let forms = native
        .design_parameter_scopes
        .iter()
        .filter(|scope| scope.kind_name() == "Form")
        .collect::<Vec<_>>();
    assert_eq!(forms.len(), 2);
    let mut definitions = std::collections::BTreeMap::new();
    let model = &decoded.ir().model;
    for occurrence in &model.occurrences {
        let definition = &occurrence.prototype;
        assert!(
            model
                .product_definitions
                .iter()
                .any(|row| &row.id == definition
                    && !matches!(row.storage, cadmpeg_ir::products::Storage::External(_))),
            "local prototype"
        );
        *definitions.entry(definition).or_insert(0usize) += 1;
    }
    assert_eq!(definitions.len(), 2);
    assert_eq!(
        definitions
            .values()
            .copied()
            .collect::<std::collections::BTreeSet<_>>(),
        [1, 2].into_iter().collect()
    );
    let mut all_cages = std::collections::BTreeSet::new();
    for scope in forms {
        let prefix = ["child-a.f3d@", "child-b.f3d@"]
            .into_iter()
            .find(|prefix| scope.id.contains(prefix))
            .unwrap();
        for id in form.committed_cages() {
            let id = format!("f3d:{prefix}{}", id.as_str().strip_prefix("f3d:").unwrap());
            assert!(decoded
                .ir()
                .geometry
                .subds
                .iter()
                .any(|cage| cage.id.as_str() == id));
            assert!(all_cages.insert(id));
        }
        assert!(decoded
            .ir()
            .native
            .namespace("f3d")
            .unwrap()
            .arenas()
            .values()
            .flatten()
            .any(|record| record.id()
                == format!("f3d:{prefix}{}", collision.strip_prefix("f3d:").unwrap())));
    }
    assert_eq!(all_cages.len(), 4);
}

/// A radial map is the source's native map, so a map that repeats a source
/// decodes with the cage and is kept whole.
#[test]
fn a_radial_map_that_repeats_a_source_decodes_and_keeps_the_map() {
    let mut program = crate::test_support::zip_fixture::generated_form_tsm();
    program.extend_from_slice(
        b"105sym 1\n105plane 0.5 0.5 0 1 1 0 0 0 0 1 0 0\n\
          105r segments 4\n105r sweep 1\n105r ef 0 1 0 2\n105r er 1 0\n\
          105r ff 0 0\n105r fr 0 0\n105r vf 0 1\n105r vr 1 0\n",
    );
    let decoded =
        super::decode(crate::test_support::zip_fixture::f3d_with_form_body_resource(&program));
    assert!(!decoded
        .report()
        .losses
        .iter()
        .any(crate::test_support::tspline_cage_given_up));
    let [subd] = decoded.ir().geometry.subds.as_slice() else {
        panic!("one cage");
    };
    let [symmetry] = subd.cage.symmetries() else {
        panic!("one symmetry");
    };
    let cadmpeg_ir::SubdSymmetryKind::Radial(radial) = symmetry.kind() else {
        panic!("radial symmetry");
    };
    let ef = radial
        .radial_maps
        .iter()
        .find(|map| map.selector == cadmpeg_ir::SubdRadialMapSelector::Ef)
        .expect("ef map");
    assert_eq!(ef.pairs, vec![[0, 1], [0, 2]]);
}

/// A repeated radial source over live edges: a pair is a neutral
/// correspondence only where its target has one source and the reverse map
/// holds its inverse. The native maps stay whole, and each affected pair is
/// charged as unresolved.
#[test]
fn a_repeated_radial_source_over_live_edges_projects_only_pairs_with_an_inverse() {
    for (reverse_edges, edge_pairs, unresolved) in [
        ("1 0", vec![[0_u32, 1]], 1),
        ("1 0 2 0", Vec::new(), 4_usize),
    ] {
        let mut program = crate::test_support::zip_fixture::generated_form_tsm();
        program.extend_from_slice(
            format!(
                "105sym 1\n105plane 0.5 0.5 0 1 1 0 0 0 0 1 0 0\n\
                 105r segments 4\n105r sweep 1\n105r ef 0 1 0 2\n105r er {reverse_edges}\n\
                 105r ff 0 0\n105r fr 0 0\n105r vf 0 1\n105r vr 1 0\n"
            )
            .as_bytes(),
        );
        let decoded =
            super::decode(crate::test_support::zip_fixture::f3d_with_form_body_resource(&program));
        let losses = &decoded.report().losses;
        assert!(!losses
            .iter()
            .any(crate::test_support::tspline_cage_given_up));
        let charged = losses
            .iter()
            .find(|loss| loss.code == crate::loss::F3dLossCode::TsplineRadialMapUnresolved.kind())
            .expect("unresolved radial pairs are charged");
        assert!(
            charged
                .message
                .starts_with(&format!("{unresolved} radial symmetry pair(s)")),
            "{}",
            charged.message
        );
        let [subd] = decoded.ir().geometry.subds.as_slice() else {
            panic!("one cage");
        };
        let [symmetry] = subd.cage.symmetries() else {
            panic!("one symmetry");
        };
        assert_eq!(symmetry.edge_pairs(), edge_pairs.as_slice());
        assert_eq!(symmetry.face_pairs(), [[0_u32, 0]]);
        assert_eq!(symmetry.vertex_pairs(), [[0_u32, 1]]);
        let cadmpeg_ir::SubdSymmetryKind::Radial(radial) = symmetry.kind() else {
            panic!("radial symmetry");
        };
        let ef = radial
            .radial_maps
            .iter()
            .find(|map| map.selector == cadmpeg_ir::SubdRadialMapSelector::Ef)
            .expect("ef map");
        assert_eq!(ef.pairs, vec![[0, 1], [0, 2]]);
    }
}
