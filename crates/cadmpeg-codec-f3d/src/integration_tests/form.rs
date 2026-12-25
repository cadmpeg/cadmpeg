use crate::records::feature::form_evidence::{
    DesignFormAvailability, DesignFormBinding, DesignFormMembership, DesignFormTarget,
};

#[test]
fn form_cage_program_failures_retain_the_active_resource_and_native_parser_loss() {
    for (valid, program) in [
        (true, crate::test_support::zip_fixture::generated_form_tsm()),
        (false, b"invalid synthetic cage program".to_vec()),
    ] {
        let bytes = crate::test_support::zip_fixture::f3d_with_form_body_resource(&program);
        let decoded = super::decode(bytes);
        let native = crate::test_support::native_fixture::f3d_native(decoded.ir());
        let evidence = native
            .design_parameter_scopes
            .iter()
            .find_map(|scope| scope.form_evidence.as_ref())
            .expect("Form source evidence");
        assert_eq!(
            matches!(evidence.membership, DesignFormMembership::Complete(_)),
            valid
        );
        assert_eq!(evidence.observations.len(), 1);
        assert_eq!(decoded.ir().geometry.subds.len(), usize::from(valid));
        assert_eq!(
            decoded
                .report()
                .losses
                .iter()
                .any(crate::test_support::tspline_cage_given_up),
            !valid
        );
        let observation = &evidence.observations[0];
        let resource = match &observation.binding {
            DesignFormBinding::Decoded(decoded) if valid => {
                decoded.resource.as_ref().expect("decoded resource")
            }
            DesignFormBinding::Undecoded(undecoded)
                if !valid && undecoded.availability == DesignFormAvailability::ActiveUndecoded =>
            {
                &undecoded.resource
            }
            _ => panic!("active Form resource"),
        };
        assert_eq!(resource.entry.as_str(), "FusionAssetName[Active]/TSplines.BlobParts/TSpline.00000000-0000-4000-8000-000000000099.tsm");
    }
}

#[test]
fn f3z_form_evidence_survives_shared_and_distinct_occurrences() {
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
        .namespace_any("f3d")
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
    let original_native = crate::test_support::native_fixture::f3d_native(unmerged.ir());
    let original_form = original_native
        .design_parameter_scopes
        .iter()
        .find_map(|scope| scope.form_evidence.as_ref())
        .unwrap();
    let original_foreign = original_form.references.iter().find(|reference| {
        matches!(&reference.target, DesignFormTarget::Document(document) if document.asset_guid == collision)
    }).unwrap();
    let foreign_group = original_foreign.group.expect("grouped foreign reference");
    let original_absent = original_form.references.iter().find(|reference| {
        matches!(&reference.target, DesignFormTarget::Local(target) if target.as_str().ends_with("#9999"))
    }).unwrap();
    let absent_group = original_absent.group.expect("grouped absent reference");
    assert!(unmerged
        .ir()
        .native
        .namespace_any("f3d")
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
    let native = crate::test_support::native_fixture::f3d_native(decoded.ir());
    let evidence = native
        .design_parameter_scopes
        .iter()
        .filter_map(|scope| scope.form_evidence.as_ref())
        .collect::<Vec<_>>();
    assert_eq!(evidence.len(), 2);
    let mut native_cages = std::collections::BTreeSet::new();
    let mut foreign_sources = std::collections::BTreeSet::new();
    for form in evidence {
        let DesignFormMembership::Partial(membership) = &form.membership else {
            panic!("partial membership")
        };
        assert_eq!(membership.members.len(), 2);
        assert!(membership.members.iter().all(|member| matches!(
            form.observations[member.observation].binding,
            DesignFormBinding::Decoded(_)
        )));
        let foreign = form.references.iter().find(|reference| matches!(&reference.target,
            DesignFormTarget::Document(document) if document.asset_guid == collision && document.link_name == collision
                && document.target_type_guid.as_deref() == Some("CD57BC48-50EC-47DC-975A-FB6DEA72F4DA")
                && document.version.as_ref().is_some_and(|version| version.key == "11111111-2222-3333-4444-555555555555" && version.urn == collision)
        )).expect("foreign reference with literal identifiers");
        assert_eq!(foreign.group, Some(foreign_group));
        assert!(foreign_sources.insert(foreign.source.clone()));
        let prefix = ["child-a.f3d@", "child-b.f3d@"]
            .into_iter()
            .find(|prefix| foreign.source.as_str().contains(prefix))
            .unwrap();
        assert!(!form.direct_references.is_empty());
        assert!(form
            .direct_references
            .iter()
            .all(|id| id.as_str().contains(prefix)));
        for list in &form.lists {
            assert!(list.source.iter().all(|id| id.as_str().contains(prefix)));
            assert!(list
                .members
                .iter()
                .all(|member| member.reference.as_str().contains(prefix)));
        }
        assert!(form
            .resources
            .iter()
            .all(|resource| resource.source.as_str().contains(prefix)));
        assert!(form.resource_states.iter().all(|state| state
            .resource
            .source
            .as_str()
            .contains(prefix)));
        assert!(form
            .positions
            .iter()
            .filter_map(|position| position.source.as_ref())
            .flatten()
            .all(|id| id.as_str().contains(prefix)));
        assert!(decoded
            .ir()
            .native
            .namespace_any("f3d")
            .unwrap()
            .arenas()
            .values()
            .flatten()
            .any(|record| record.id()
                == format!("f3d:{prefix}{}", collision.strip_prefix("f3d:").unwrap())));
        let absent = form
            .references
            .iter()
            .find(|reference| {
                matches!(&reference.target,
            DesignFormTarget::Local(target) if target.as_str().ends_with("#9999"))
            })
            .unwrap();
        assert_eq!(absent.group, Some(absent_group));
        let DesignFormTarget::Local(absent) = &absent.target else {
            panic!("unexpected branch")
        };
        assert!(absent.as_str().contains(prefix));
        assert!(!decoded
            .ir()
            .native
            .namespace_any("f3d")
            .unwrap()
            .arenas()
            .values()
            .flatten()
            .any(|record| record.id() == absent.as_str()));
        assert!(form
            .observations
            .iter()
            .any(|observation| observation.paths.iter().any(|path| path.contains(absent))));
        let mut entries = Vec::new();
        for observation in &form.observations {
            if let DesignFormBinding::Decoded(binding) = &observation.binding {
                assert!(binding.cage.as_str().contains(prefix));
                assert!(decoded
                    .ir()
                    .geometry
                    .subds
                    .iter()
                    .any(|cage| cage.id == binding.cage));
                assert!(native_cages.insert(binding.cage.as_str().to_owned()));
                if let Some(resource) = &binding.resource {
                    assert!(resource.source.as_str().contains(prefix));
                    entries.push(resource.entry.as_str());
                }
            }
        }
        assert_eq!(entries, [
            "FusionAssetName[Active]/TSplines.BlobParts/TSpline.00000000-0000-4000-8000-000000000099.tsm",
            "FusionAssetName[Active]/TSplines.BlobParts/TSpline.00000000-0000-4000-8000-000000000100.tsm",
        ]);
        let association = form
            .associations
            .iter()
            .find(|association| association.resource.source.as_str().ends_with("#1720"))
            .expect("cage resource association");
        assert!(association.cage.as_str().contains(prefix));
        assert!(association.resource.source.as_str().contains(prefix));
        assert!(form.observations.iter().any(|observation| matches!(&observation.binding, DesignFormBinding::Decoded(binding) if binding.cage == association.cage)));
        assert_eq!(association.resource.entry, "FusionAssetName[Active]/TSplines.BlobParts/TSpline.00000000-0000-4000-8000-000000000099.tsm");
    }
    assert_eq!(native_cages.len(), 4);
    assert_eq!(foreign_sources.len(), 2);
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
                .contains(&format!(".tsm: {unresolved} radial symmetry pair(s)")),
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

/// The creased edges, and the corner, crease and smooth vertices, of the only
/// cage of a design.
fn sharpness(bytes: &[u8]) -> (usize, [usize; 3]) {
    let decoded = super::decode(bytes.to_vec());
    let code = crate::loss::F3dLossCode::TsplineSharpListAssumed.kind();
    assert!(decoded.report().losses.iter().all(|loss| loss.code != code));
    let [subd] = decoded.ir().geometry.subds.as_slice() else {
        panic!("one cage");
    };
    let edges = subd.cage.edges().iter();
    let creases = edges.filter(|edge| edge.tag == cadmpeg_ir::SubdEdgeTag::Crease);
    let tagged = |tag: cadmpeg_ir::SubdVertexTag| {
        let vertices = subd.cage.vertices().iter();
        vertices.filter(|vertex| vertex.tag == tag).count()
    };
    (
        creases.count(),
        [
            tagged(cadmpeg_ir::SubdVertexTag::Corner),
            tagged(cadmpeg_ir::SubdVertexTag::Crease),
            tagged(cadmpeg_ir::SubdVertexTag::Smooth),
        ],
    )
}

/// Fusion evaluates the 40 x 30 mm plane to a rectangle with four sharp
/// corners, so the corner vertices of its cage are corners.
#[test]
fn a_fusion_form_plane_keeps_its_four_corners_sharp() {
    let bytes = include_bytes!("../../../../corpus/f3d/form_plane.f3d");
    assert_eq!(sharpness(bytes), (8, [4, 4, 1]));
}

/// Fusion evaluates the sharp 3 mm thicken of the plane to a block of
/// 3600 mm3 with twelve straight edges, so the cage edges along them are
/// creases although no cage face has a free side.
#[test]
fn a_fusion_sharp_thicken_creases_the_edges_of_the_block() {
    let bytes = include_bytes!("../../../../corpus/f3d/form_plane_thickened.f3d");
    assert_eq!(sharpness(bytes), (20, [8, 8, 2]));
}
