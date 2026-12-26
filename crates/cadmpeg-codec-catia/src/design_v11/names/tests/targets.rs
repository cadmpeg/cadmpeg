// SPDX-License-Identifier: Apache-2.0
//! The current geometry of synthetic selections (`catia.md` §7.7).

use cadmpeg_ir::pmi::PmiTarget;

use super::*;

const ROOT: u8 = 40;
const WIRE: u8 = 50;
const PLANE: u8 = 51;

/// The selection `ROOT` of the face that `text` names.
fn face_selection(text: &str, of: &[u8]) -> Vec<NamedEntity> {
    vec![
        NamedEntity::new(ROOT, "FeatureRSUR").one("Label", 41),
        NamedEntity::new(41, "BrpRsur").one("_Support", 42),
        label(42, text, of),
    ]
}

/// The targets of the selection `ROOT` on a tetrahedron. The pad makes the
/// faces with `keys`. The faces of each pair in `apart` do not meet.
fn targets_of(
    selection: Vec<NamedEntity>,
    keys: [&'static str; 4],
    apart: &[[usize; 2]],
) -> Vec<PmiTarget> {
    let members = keys
        .iter()
        .zip(0..)
        .map(|(key, at)| member(11 + at, 2, key, &[], &[0x21 + at]))
        .collect::<Vec<_>>();
    let results = [result(2, PAD_SOLID, &[11, 12, 13, 14], &[])];
    targets_in(selection, &synthetic::report(12, &results, &members), apart)
}

fn targets_in(selection: Vec<NamedEntity>, report: &[u8], apart: &[[usize; 2]]) -> Vec<PmiTarget> {
    let mut records = part(side(FIRST), end(SECOND));
    records.extend(selection);
    let stream = named_part(&[PAD, DRAFT, FILLET, PATTERN], records);
    let native = CatiaNative::decode(&stream);
    let records = NamedRecords::new(&stream, &native);
    let data = synthetic::segment(report);
    let segments = crate::container::finjpl_segments(&crate::container::BodyExtent::whole(&data));
    let reports = crate::naming_report::read(&data, &segments);
    let (mut ir, faces) = tagged_tetrahedron();
    let geometry = &mut ir.geometry;
    for pair in apart {
        let pair = pair.map(|at| &faces[at].0);
        let owners = geometry
            .loops
            .iter()
            .map(|it| (it.id.clone(), it.face.clone()));
        let owners = owners.collect::<BTreeMap<_, _>>();
        let common = geometry.edges.iter().find(|edge| {
            let mut beside = geometry.coedges.iter().filter(|it| it.edge == edge.id);
            beside.all(|it| pair.contains(&&owners[&it.owner_loop]))
        });
        let common = common.expect("an edge of the two faces").id.clone();
        geometry.coedges.retain(|it| it.edge != common);
        geometry.edges.retain(|it| it.id != common);
    }
    let mut features = stated();
    features.features.insert(u32::from(PLANE), id(PLANE));
    let selections = with_service_context(|ctx| {
        let mut names = Names::new(
            ctx,
            &records,
            native.object_graphs[0].id.as_str(),
            &reports,
            &BTreeMap::new(),
            &HashMap::new(),
            features,
        );
        names.place(&ir.geometry);
        names
            .selections(&ir.geometry)
            .expect("the service profile admits the selections")
    });
    let key = record_key(native.object_graphs[0].byte_offset, ROOT.into());
    let targets = selections.targets.get(&key).cloned().unwrap_or_default();
    let faces = targets.iter().filter_map(|target| match target {
        PmiTarget::Face { face } => Some(face.clone()),
        _ => None,
    });
    let faces = faces.collect::<Vec<_>>();
    assert_eq!(
        selections.faces.get(&key),
        (!faces.is_empty()).then_some(&faces)
    );
    targets
}

fn faces(of: &[usize]) -> Vec<PmiTarget> {
    let faces = tagged_tetrahedron().1;
    let face = |at: &usize| PmiTarget::Face {
        face: faces[*at].0.clone(),
    };
    of.iter().map(face).collect()
}

#[test]
fn the_limits_of_a_face_label_select_its_piece_of_a_divided_face() {
    let limited = |limit: &str| {
        let mut selection = face_selection("2(E,2)", &[PAD_SOLID]);
        selection[1] = selection[1].clone().list("_Limits", &[43]);
        selection.push(label(43, limit, &[PAD_SOLID]));
        selection
    };
    let keys = ["2", "3", "4", "2"];
    let whole = face_selection("2(E,2)", &[PAD_SOLID]);
    assert_eq!(targets_of(whole, keys, &[[0, 3]]), faces(&[0, 3]));
    // Only the piece at face 0 meets the limit.
    let divided = &[[0, 3], [1, 3]];
    assert_eq!(targets_of(limited("2(E,3)"), keys, divided), faces(&[0]));
    // Both pieces meet the limit.
    assert_eq!(targets_of(limited("2(E,3)"), keys, &[[0, 3]]), []);
    // No piece meets the limit, or the limit has no current face.
    let clear = &[[0, 3], [1, 3], [0, 1]];
    assert_eq!(targets_of(limited("2(E,3)"), keys, clear), []);
    assert_eq!(targets_of(limited("2(E,9)"), keys, divided), []);
}

#[test]
fn an_edge_label_selects_the_one_chain_between_its_faces() {
    let edge = |label_record: NamedEntity| {
        vec![
            NamedEntity::new(ROOT, "BRepFtrWithContract").one("Label", 41),
            label_record.list("_Supports", &[42, 43]),
            NamedEntity::new(42, "BrpRsur").one("_Support", 44),
            NamedEntity::new(43, "BrpRsur").one("_Support", 45),
            label(44, "2(E,2)", &[PAD_SOLID]),
            label(45, "2(E,3)", &[PAD_SOLID]),
        ]
    };
    let label_record = NamedEntity::new(41, "BrpIRedge");
    let edges = |keys, apart: &[[usize; 2]]| {
        let targets = targets_of(edge(label_record.clone()), keys, apart);
        assert!(targets
            .iter()
            .all(|it| matches!(it, PmiTarget::Edge { .. })));
        targets.len()
    };
    assert_eq!(edges(["2", "3", "4", "5"], &[]), 1);
    // The two parts of a divided face continue the edge.
    assert_eq!(edges(["2", "3", "4", "2"], &[]), 2);
    // Opposite edges of the tetrahedron have no common vertex.
    assert_eq!(edges(["2", "3", "3", "2"], &[[0, 2], [1, 3]]), 0);
    assert_eq!(edges(["2", "3", "4", "5"], &[[0, 1]]), 0);
    assert_eq!(edges(["2", "4", "5", "6"], &[]), 0);
    let limited = edge(label_record.list("_BeginLimits", &[45]));
    assert_eq!(targets_of(limited, ["2", "3", "4", "5"], &[]), []);
}

#[test]
fn a_stored_name_finds_its_face_where_a_part_of_it_has_no_reading() {
    let report = |key| {
        synthetic::report(
            12,
            &[
                result(1, WIRE, &[11], &[]),
                result(2, PAD_SOLID, &[12], &[1]),
            ],
            &[
                member(11, 1, key, &[], &[]),
                member(12, 2, "", &[11], &[0x22]),
            ],
        )
    };
    let selection = || {
        let mut selection = face_selection("2(E(E,3))", &[PAD_SOLID, WIRE]);
        selection.push(NamedEntity::new(WIRE, "Skt2DWire"));
        selection
    };
    assert_eq!(targets_in(selection(), &report("3"), &[]), faces(&[1]));
    assert_eq!(targets_in(selection(), &report("4"), &[]), []);
}

#[test]
fn a_merged_name_is_the_set_of_the_names_of_its_faces() {
    let report = synthetic::report(
        12,
        &[
            result(1, PAD_SOLID, &[11, 12, 13], &[]),
            result(2, DRAFT_SOLID, &[14, 15], &[1]),
            result(3, FILLET_SOLID, &[14, 16], &[2]),
        ],
        &[
            member(11, 1, "1", &[], &[]),
            member(12, 1, "2", &[], &[]),
            member(13, 1, "3", &[], &[]),
            member(14, 2, "", &[12, 11], &[0x21]),
            member(15, 2, "", &[13], &[]),
            member(16, 3, "", &[14, 15], &[0x23]),
        ],
    );
    let of = |text, entities: &[u8]| targets_in(face_selection(text, entities), &report, &[]);
    let pad = [PAD_SOLID; 4];
    assert_eq!(of("2(S(E,1)(E,2))", &pad[..2]), faces(&[0]));
    // A merged face of a merged face has the faces of both.
    assert_eq!(of("2(S(E,3)(E,1)(E,2))", &pad[..3]), faces(&[2]));
    assert_eq!(of("2(S(S(E,1)(E,2))(E,3))", &pad[..3]), faces(&[2]));
    assert_eq!(of("2(S(E,1)(E,3))", &pad[..2]), []);
}

#[test]
fn a_face_label_of_a_plane_selects_the_plane_feature() {
    let select = |class| {
        let mut selection = face_selection("2(E)", &[PLANE]);
        selection.push(NamedEntity::new(PLANE, class));
        targets_of(selection, ["2", "3", "4", "5"], &[])
    };
    let plane = PmiTarget::Feature { feature: id(PLANE) };
    assert_eq!(select("GSMPlane"), [plane]);
    assert_eq!(select("GSMPoint"), []);
}
