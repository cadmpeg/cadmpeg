// SPDX-License-Identifier: Apache-2.0
//! Offset records whose sources are elements of another document (§5.5).

use super::*;
use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::selection::PickTarget;

const EXTERNAL: &str = "CLSID_JExtRefObject";
const UNCHECKED: SolidEdgeLossCode = SolidEdgeLossCode::SketchExternalProjectionUnchecked;

/// An external object that names the reverse site 500.
fn external(id: u32) -> Member {
    let mut body = vec![0_u8; 64 - 8];
    put_u32(&mut body, 16, 500);
    (id, EXTERNAL, body)
}

/// An external object of the older form, which names the node 501.
fn older_external(id: u32) -> Member {
    let mut body = vec![0_u8; 64 - 8];
    put_u32(&mut body, 20, 501);
    (id, EXTERNAL, body)
}

/// The objects that the external objects name.
fn link_targets() -> Vec<Member> {
    vec![
        (500, "CLSID_JReverseSite", vec![0_u8; 24]),
        (501, "CLSID_JInterPartNode", vec![0_u8; 64]),
    ]
}

fn linked(curves: Vec<Member>, mut sources: Vec<Member>, record: Vec<u8>) -> DecodeResult {
    sources.extend(link_targets());
    sketch(curves, sources, OFFSET, record)
}

fn circle(id: u32) -> Member {
    (id, "CLSID_JCircle2d", circle_body(0.03, 0.01, 0.004))
}

fn definition(result: &DecodeResult, member: u32) -> &EntityDefinition<Planar> {
    let suffix = format!("#{member}");
    let mut entities = result.ir().design.sketch_entities.iter();
    let entity = entities.find(|entity| entity.id.as_str().ends_with(&suffix));
    &entity.unwrap().definition
}

/// The name of the native pick that is the source of the curve of `member`.
fn source_name(result: &DecodeResult, member: u32) -> &str {
    let EntityDefinition::Defined { form, .. } = definition(result, member) else {
        panic!("expected a defined entity");
    };
    let EntityForm::Derived(derivation) = form.as_ref() else {
        panic!("expected a derived form, got {form:?}");
    };
    let Picks::Named(picks) = &derivation.source.picks else {
        panic!("expected named picks");
    };
    let [pick] = picks.as_slice() else {
        panic!("expected one pick");
    };
    assert_eq!(pick.target, PickTarget::Native { within: None });
    assert!(pick.witness.is_none());
    let Some(NativeNameValue::Text(name)) = pick.native.as_ref().map(|name| &name.value) else {
        panic!("expected a text name, got {:?}", pick.native);
    };
    name.as_str()
}

fn assert_unread(result: &DecodeResult, members: &[u32], case: &str) {
    for &member in members {
        assert_eq!(stated(result, member), Stated::Free, "{case}, {member}");
    }
    assert!(relations(result).is_empty(), "{case}");
    assert_eq!(losses(result), [1, 0, 0], "{case}");
    assert_eq!(count(result, UNCHECKED), 0, "{case}");
}

#[test]
fn each_offset_form_states_projections_of_external_elements() {
    for form in OFFSET_FORMS {
        for pair_count in [1_u32, 2] {
            let curves = (0..pair_count).map(|i| line(200 + i, row(i))).collect();
            let sources = (0..pair_count).map(|i| external(400 + i)).collect();
            let pairs: Vec<_> = (0..pair_count).map(|i| (400 + i, 200 + i)).collect();
            let result = linked(curves, sources, offset_record(form, &pairs, 0.0, 1));
            for i in 0..pair_count {
                assert_eq!(stated(&result, 200 + i), Stated::Project, "{form:?}");
                assert_eq!(
                    source_name(&result, 200 + i),
                    format!("{EXTERNAL} {}", 400 + i),
                    "{form:?}"
                );
            }
            assert!(relations(&result).is_empty(), "{form:?}");
            assert_eq!(losses(&result), [0, 0, 0], "{form:?}");
            assert_eq!(count(&result, UNCHECKED), 1, "{form:?}");
        }
    }
}

#[test]
fn a_projection_of_an_external_element_keeps_the_saved_curve() {
    let curves = || {
        vec![
            line(200, row(1)),
            circle(201),
            arc(202, 0.01, 0.0, FRAC_PI_2),
        ]
    };
    let free = decode(build_doc(&[200, 201, 202], curves()));
    let result = linked(
        curves(),
        vec![external(400), external(401), older_external(402)],
        offset_record((36, 36), &[(400, 200), (401, 201), (402, 202)], 0.0, 1),
    );
    for member in 200..203 {
        assert_eq!(stated(&result, member), Stated::Project, "{member}");
        let saved = definition(&free, member).solved_curve();
        assert!(saved.is_some(), "{member}");
        assert_eq!(definition(&result, member).solved_curve(), saved);
    }
    assert_eq!(losses(&result), [0, 0, 0]);
    assert_eq!(count(&result, UNCHECKED), 1);
}

#[test]
fn curves_of_the_older_classes_are_projections_of_external_elements() {
    let older = |(id, _, body): Member, class| (id, class, body);
    for curve in [
        older(line(200, row(0)), "Line Object"),
        older(circle(200), "Circle Object"),
        older(arc(200, 0.01, 0.0, FRAC_PI_2), "Arc Object"),
    ] {
        let class = curve.1;
        let record = offset_record((40, 40), &[(400, 200)], 0.0, 1);
        let result = linked(vec![curve], vec![older_external(400)], record);
        assert_eq!(stated(&result, 200), Stated::Project, "{class}");
        assert_eq!(losses(&result), [0, 0, 0], "{class}");
        assert_eq!(count(&result, UNCHECKED), 1, "{class}");
    }
}

#[test]
fn an_external_source_with_another_kind_or_a_distance_is_unread() {
    for form in OFFSET_FORMS {
        for (distance, kind) in [(0.0, 0), (0.0, 2), (0.003, 1), (-0.003, 1), (0.003, 0)] {
            let record = offset_record(form, &[(400, 200)], distance, kind);
            let result = linked(vec![line(200, row(0))], vec![external(400)], record);
            assert_unread(&result, &[200], &format!("{form:?}, {distance}, {kind}"));
        }
    }
}

#[test]
fn an_external_source_beside_another_source_is_unread() {
    let pairs_with = |source| offset_record((42, 40), &[(400, 200), (source, 201)], 0.0, 1);
    let curves = || vec![line(200, row(0)), line(201, row(1)), line(202, row(2))];
    for (case, source) in [("proxy", 401), ("sketch curve", 202), ("no object", 499)] {
        let sources = vec![external(400), line_proxy(401, row(1))];
        let result = linked(curves(), sources, pairs_with(source));
        assert_unread(&result, &[200, 201, 202], case);
    }
}

#[test]
fn an_absent_source_is_unread() {
    let record = offset_record((36, 36), &[(499, 200)], 0.0, 1);
    let result = linked(vec![line(200, row(0))], Vec::new(), record);
    assert_unread(&result, &[200], "absent source");
}

#[test]
fn an_external_source_of_a_sketch_point_or_an_absent_curve_is_unread() {
    let mut point = vec![0_u8; 30 - 8];
    put_f64(&mut point, 10, 0.001);
    put_f64(&mut point, 18, 0.002);
    let curves = vec![line(200, row(0)), (201, "CLSID_JPoint2d", point)];
    for result_member in [201, 299] {
        let pairs = [(400, 200), (401, result_member)];
        let result = linked(
            curves.clone(),
            vec![external(400), external(401)],
            offset_record((36, 36), &pairs, 0.0, 1),
        );
        assert_unread(&result, &[200], &format!("{result_member}"));
    }
}

#[test]
fn the_first_of_two_records_states_the_source_of_a_curve() {
    for (first, second, unchecked) in [(400, 401, 1), (400, 402, 1), (402, 400, 0)] {
        let record = |source| offset_record((36, 36), &[(source, 200)], 0.0, 1);
        let mut objects = vec![
            line(200, row(0)),
            external(400),
            external(401),
            line_proxy(402, row(0)),
            (300, OFFSET, record(first)),
            (301, OFFSET, record(second)),
        ];
        objects.extend(link_targets());
        let result = decode(build_doc(&[200, 300, 301], objects));
        assert_checks(&result);
        assert_eq!(stated(&result, 200), Stated::Project, "{first}, {second}");
        if first == 400 {
            assert_eq!(source_name(&result, 200), format!("{EXTERNAL} 400"));
        }
        assert_eq!(losses(&result), [1, 0, 0], "{first}, {second}");
        assert_eq!(count(&result, UNCHECKED), unchecked, "{first}, {second}");
    }
}
