// SPDX-License-Identifier: Apache-2.0
//! The sketch-driven `Extrude` a design writes in place of its Base Feature
//! (f3d.md §3.1, "Records of a sketch-driven Extrude", "Side faces" and
//! "Side-face walk"), decoded back and read from the archive's Design
//! segment.

use cadmpeg_test_support::design::{self, resolved_length};
use std::collections::BTreeSet;

use cadmpeg_ir::codec::write::MissingStateForm;
use cadmpeg_ir::design::configuration::FeatureStateOverride;
use cadmpeg_ir::design::construction::Construction;
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::sketch::{
    DefiningRole, DistanceAxis, EntityDefinition, Planar, PlanarCurve, SketchEntity, SketchPlane,
    SketchRelation,
};
use cadmpeg_ir::design::ops::swept::{Extrude, ExtrudeDirection, ExtrudeOrigin};
use cadmpeg_ir::design::options::{
    BodyForm, Boolean, NativeOptions, SolidOutput, SymmetricMeasure,
};
use cadmpeg_ir::design::parameter::DesignParameter;
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::design::refs::{Member, Position};
use cadmpeg_ir::design::regions::Arrangement;
use cadmpeg_ir::design::selection::{Ordered, PickTarget, Picks, PrincipalEntity, Selection};
use cadmpeg_ir::design::units::UnitSymbol;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::scalar::{Angle, Length, PositiveLength};

use super::super::extrude::profile::{profile, LoopEntry, ProfileLoop};
use super::super::sketch::{
    CurveGeometry, Entity, OriginPlane, PlannedCurve, PlannedSketch, Support,
};
use super::configurations::configuration;
use super::roster::segment;
use super::sketch::{
    datum, entity_id, feature, feature_id, fixed_clock_tables, frame, picked, point2, principal,
    sketch_id, unread, Source,
};
use super::{
    loss, neutral, number, parameter, parameter_id, residual_note, scoped_cube, utf16_at, write,
    write_bytes, write_bytes_as, EXTRUDE, SKETCH,
};

mod arcs;
mod construction;
mod faces;
mod fallback;
mod history;
mod holes;
mod owned;
mod regions;
mod reversed;
mod stored_sketch_shape;

const TOLERANCE: f64 = 1e-9;
/// The distance within which the arrangement lets two curves touch, in cm.
const CONTACT: f64 = 1e-6;
/// The cube's edge, in mm.
const SIDE: f64 = 10.0;
/// The loss code of a feature written without its state.
const EVALUATION_MISSING: &str = "export/evaluation.missing";

/// The cube's bottom square on `XY`, drawn counterclockwise about +Z as
/// four lines whose corners are four points with two roles each.
fn square() -> Source {
    square_drawn([false; 4])
}

/// [`square`] with line `l<i + 1>` drawn from its counterclockwise end to
/// its start where `against[i]`.
fn square_drawn(against: [bool; 4]) -> Source {
    let mut sketch = Source::new(
        "profile",
        picked(principal(PrincipalEntity::XyPlane)),
        frame([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
    );
    let corners = [(0.0, 0.0), (SIDE, 0.0), (SIDE, SIDE), (0.0, SIDE)];
    let role = |line: usize, start: bool| {
        if start == against[line] {
            DefiningRole::End
        } else {
            DefiningRole::Start
        }
    };
    for (index, (u, v)) in corners.iter().enumerate() {
        let before = (index + 3) % 4;
        let start_of = format!("l{}", index + 1);
        let end_of = format!("l{}", before + 1);
        sketch.entity(
            &format!("p{}", index + 1),
            PlanarCurve::Point(point2(*u, *v)),
            &[
                (start_of.as_str(), role(index, true)),
                (end_of.as_str(), role(before, false)),
            ],
        );
    }
    for (index, corner) in corners.iter().enumerate() {
        let (start, end) = if against[index] {
            (corners[(index + 1) % 4], *corner)
        } else {
            (*corner, corners[(index + 1) % 4])
        };
        sketch.entity(
            &format!("l{}", index + 1),
            PlanarCurve::Line {
                start: point2(start.0, start.1),
                end: point2(end.0, end.1),
            },
            &[],
        );
    }
    sketch
}

fn extrude(span: Span<Length>) -> Extrude {
    Extrude {
        profile: whole(&sketch_id("profile")),
        loops: None,
        direction: Some(ExtrudeDirection::ProfileNormal { reversed: None }),
        origin: Some(ExtrudeOrigin::ProfilePlane),
        span: Some(span),
        draft: None,
        fit: None,
        outside: None,
        sheet_cut: None,
        output: SolidOutput {
            body: Some(BodyForm::Solid),
            boolean: Some(Boolean::NewBody),
        },
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }
}

fn blind() -> Span<Length> {
    Span::Between {
        start: Box::new(Limit::AtOrigin),
        end: Box::new(Limit::Amount(Dimension::Parameter(parameter_id("d1")))),
    }
}

/// The unit cube as `Sketch` (the bottom square on `XY`), `Extrude` (one
/// side, the cube's height, `D1 = 10 mm`), and a datum plane after it, with
/// the current state after the datum. `later` adds a `Sketch` of one line
/// after the extrude.
fn sketch_and_extrude(span: Span<Length>, later: bool) -> CadIr {
    sketch_and_extrude_of(square(), span, later)
}

/// [`sketch_and_extrude`] with `profile` as the extrude's sketch.
fn sketch_and_extrude_of(profile: Source, span: Span<Length>, later: bool) -> CadIr {
    let mut ir = scoped_cube();
    let extrude_id = FeatureId::mint(EXTRUDE).expect("identity grammar");
    ir.design
        .features
        .retain(|record| record.id.as_str() != SKETCH && record.id != extrude_id);
    let sketch = profile.add_to(&mut ir);
    ir.design.features.push(feature(
        "extrude",
        FeatureOperation::Extrude(Box::new(extrude(span))),
    ));
    let mut members = vec![Member::Feature(sketch), Member::Feature(extrude_id)];
    if later {
        let mut line = Source::new(
            "later",
            picked(principal(PrincipalEntity::XyPlane)),
            frame([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        );
        line.entity(
            "line",
            PlanarCurve::Line {
                start: point2(1.0, 1.0),
                end: point2(3.0, 2.0),
            },
            &[],
        );
        members.push(Member::Feature(line.add_to(&mut ir)));
    }
    let after = datum("after", PrincipalEntity::XzPlane);
    let after_id = after.id.clone();
    ir.design.features.push(after);
    members.push(Member::Feature(after_id.clone()));
    let Some(Container::Ordered {
        members: timeline, ..
    }) = ir.design.containers.first_mut()
    else {
        panic!("the cube's timeline");
    };
    *timeline = members;
    ir.design.scopes[0].current[0].at = Position::After(Member::Feature(after_id));
    let depth = ir
        .design
        .parameters
        .iter_mut()
        .find(|parameter| parameter.id == parameter_id("d1"))
        .expect("the extrude's depth");
    depth.definition = neutral(number(SIDE, Some(UnitSymbol::Mm)));
    depth.value = Some(ParameterValue::Number(crate::test_support::real(SIDE)));
    ir
}

/// The decoded features' kinds in timeline order.
pub(super) fn kinds(decoded: &CadIr) -> Vec<&'static str> {
    let native = super::f3d_native(decoded);
    let ordinals = crate::design::features::ordinals(
        &native.design_parameter_scopes,
        &native.design_feature_timelines,
    );
    let mut features = crate::design::features::read(
        &native.design_parameter_scopes,
        &ordinals,
        &native.design_sketch_placements,
        &mut Vec::new(),
    );
    features.sort_by_key(|feature| feature.ordinal);
    features
        .iter()
        .filter_map(|feature| match feature.scope.kind() {
            crate::records::feature::scope::DesignFeatureKind::Sketch => Some("sketch"),
            crate::records::feature::scope::DesignFeatureKind::Extrude => Some("extrude"),
            crate::records::feature::scope::DesignFeatureKind::BaseFeature => Some("base"),
            _ => None,
        })
        .collect()
}

fn decoded_extrude(decoded: &CadIr) -> &cadmpeg_ir::design::feature::Feature {
    decoded
        .design
        .features
        .iter()
        .find(|feature| matches!(feature.definition.operation, FeatureOperation::Extrude(_)))
        .expect("a decoded Extrude")
}

/// Resolve the end of the decoded one-sided span through its design parameter.
#[track_caller]
fn decoded_depth(decoded: &CadIr) -> f64 {
    let FeatureOperation::Extrude(extrude) = &decoded_extrude(decoded).definition.operation else {
        panic!("unexpected branch")
    };
    let Some(Span::Between { start, end }) = &extrude.span else {
        panic!("one-sided span: {:?}", extrude.span)
    };
    assert!(matches!(**start, Limit::AtOrigin));
    let Limit::Amount(amount) = &**end else {
        panic!("blind end: {end:?}")
    };
    resolved_length(decoded, amount)
}

#[test]
fn the_extrude_replaces_the_base_feature() {
    let (report, decoded) = write(&sketch_and_extrude(blind(), false));
    assert_eq!(
        kinds(&decoded),
        ["sketch", "extrude"],
        "{:#?}",
        report.losses
    );
    let FeatureOperation::Extrude(extrude) = &decoded_extrude(&decoded).definition.operation else {
        panic!("unexpected branch")
    };
    assert!(
        matches!(extrude.profile.picks, Picks::Named(_)),
        "{:?}",
        extrude.profile
    );
    assert!((decoded_depth(&decoded) - SIDE).abs() <= TOLERANCE);
    assert_eq!(extrude.output.boolean, Some(Boolean::NewBody));
    assert_ne!(extrude.output.body, Some(BodyForm::Sheet));
    assert!(
        loss(&report, EVALUATION_MISSING)
            .iter()
            .all(|message| !message.contains(EXTRUDE)),
        "{:#?}",
        report.losses
    );
}

/// [`sketch_and_extrude`] with `state` on the extrude.
fn extrude_with(state: impl Fn(&mut cadmpeg_ir::design::feature::Feature)) -> CadIr {
    let mut ir = sketch_and_extrude(blind(), false);
    let mut features = ir.design.features.iter_mut();
    state(features.find(|held| held.id.as_str() == EXTRUDE).unwrap());
    ir
}

#[test]
fn an_extrude_with_a_state_that_no_item_holds_is_not_written_as_complete() {
    use cadmpeg_ir::design::ops::assembly::AssemblyContext;

    let placement = Construction::new(Vec::new(), None);
    let assembly = AssemblyContext {
        participants: std::collections::BTreeMap::new(),
    };
    for ir in [
        extrude_with(|held| held.unstated = Some(cadmpeg_ir::topology::Unstated::Members)),
        extrude_with(|held| held.placement = Some(Box::new(placement.clone()))),
        extrude_with(|held| held.definition.assembly = Some(assembly.clone())),
    ] {
        let (report, decoded) = write(&ir);
        assert!(!kinds(&decoded).contains(&"extrude"));
        let missing = loss(&report, EVALUATION_MISSING).join("\n");
        assert!(missing.contains(EXTRUDE), "{missing}");
    }
}

#[test]
fn a_written_extrude_names_the_treatment_of_its_result_that_no_record_holds() {
    use cadmpeg_ir::design::feature::FuzzyTolerance;

    let named = |ir: &CadIr| {
        let (report, decoded) = write(ir);
        assert_eq!(kinds(&decoded), ["sketch", "extrude"]);
        let mut losses = report.losses.iter();
        losses.any(|loss| {
            loss.message.contains("splitter boundaries") && loss.message.contains(EXTRUDE)
        })
    };
    let tolerance = |stated: FuzzyTolerance| {
        extrude_with(move |held| held.definition.fuzzy_tolerance = Some(stated.clone()))
    };
    assert!(named(&extrude_with(
        |held| held.definition.refine = Some(true)
    )));
    assert!(named(&tolerance(FuzzyTolerance::Automatic)));
    assert!(!named(&extrude_with(
        |held| held.definition.refine = Some(false)
    )));
    assert!(!named(&tolerance(FuzzyTolerance::KernelDefault)));
}

#[test]
fn an_extrude_with_an_unread_limit_is_not_written_as_blind() {
    let span = Span::Between {
        start: Box::new(Limit::AtOrigin),
        end: Box::new(Limit::Unread),
    };
    let (report, decoded) = write(&sketch_and_extrude(span, false));
    assert!(!kinds(&decoded).contains(&"extrude"));
    let missing = loss(&report, EVALUATION_MISSING).join("\n");
    assert!(
        missing.contains(EXTRUDE) && missing.contains("extent"),
        "{missing}"
    );
}

#[test]
fn an_extrude_with_an_unread_native_option_is_not_written_as_undrafted() {
    use cadmpeg_ir::design::options::NativeOption;
    use cadmpeg_ir::scalar::Angle;

    let mut ir = sketch_and_extrude(blind(), false);
    let feature = ir
        .design
        .features
        .iter_mut()
        .find(|feature| feature.id.as_str() == EXTRUDE)
        .unwrap();
    let FeatureOperation::Extrude(extrude) = &mut feature.definition.operation else {
        panic!("expected extrude")
    };
    extrude.native_options.insert(
        cadmpeg_ir::codec_name!("sldprt:draft_angle"),
        NativeOption::Angle(Dimension::Literal(Angle::new(0.1).unwrap())),
    );
    let (report, decoded) = write(&ir);
    assert!(!kinds(&decoded).contains(&"extrude"));
    assert!(report
        .losses
        .iter()
        .any(|loss| loss.message.contains(EXTRUDE)));
}

/// The decode of a written design holds native feature scopes, which hold
/// no byte form without the source file: the rewrite takes the design from
/// its neutral records and names that reason (cadir-v11.md §3.4, W2).
#[test]
fn a_decoded_design_is_rewritten_from_its_neutral_records() {
    let (_, mut decoded) = write(&sketch_and_extrude(blind(), false));
    assert!(!crate::test_support::native_fixture::f3d_native(&decoded)
        .design_parameter_scopes
        .is_empty());
    decoded.source = None;
    let (report, rewritten) = write(&decoded);
    let omitted = loss(&report, "export/native.records-omitted").join("\n");
    assert!(
        omitted.contains(
            "of the Design stream, which the generator writes from the design's neutral records"
        ),
        "{omitted}"
    );
    assert!(
        !omitted.contains("cannot write them consistently"),
        "{omitted}"
    );
    assert!(!kinds(&rewritten).is_empty(), "{:#?}", report.losses);
}

/// The Design stream stores the state of the active row (f3d.md §1.2), so a
/// timeline written in place of a native Design holds the definition that the
/// active configuration gives a feature.
#[test]
fn a_rewritten_design_holds_the_active_configurations_definition() {
    let (_, mut decoded) = write(&sketch_and_extrude(blind(), false));
    decoded.source = None;
    let scope = decoded.design.scopes[0].definition.clone();
    let id = decoded_extrude(&decoded).id.clone();
    let feature = decoded
        .design
        .features
        .iter_mut()
        .find(|feature| feature.id == id)
        .unwrap();
    let mut active = configuration("Active");
    active.scope = scope.clone();
    active.overrides.features.insert(
        id.clone(),
        FeatureStateOverride {
            suppressed: None,
            definition: Some(feature.definition.clone()),
        },
    );
    let mut other = configuration("Other");
    other.scope = scope;
    let FeatureOperation::Extrude(extrude) = &mut feature.definition.operation else {
        panic!("unexpected branch")
    };
    extrude.span = Some(Span::Between {
        start: Box::new(Limit::AtOrigin),
        end: Box::new(Limit::Amount(Dimension::Literal(
            Length::new(SIDE / 2.0).unwrap(),
        ))),
    });
    decoded.design.scopes[0].active_configuration = Some(active.id.clone());
    decoded.design.configurations = vec![active, other];
    for form in [
        MissingStateForm::GeometryTrue,
        MissingStateForm::HistoryTrue,
    ] {
        let (report, rewritten, _) = write_bytes_as(&decoded, form);
        assert_eq!(
            kinds(&rewritten),
            ["sketch", "extrude"],
            "{:#?}",
            report.losses
        );
        assert!((decoded_depth(&rewritten) - SIDE).abs() <= TOLERANCE);
        let edits = loss(&report, "export/edit.dropped").join("\n");
        assert!(
            edits.contains("Other") && edits.contains(&format!("features[{id}].definition")),
            "{:#?}",
            report.losses
        );
    }
}

/// The regenerated Design stream names the result body and its faces, so
/// the decoded names on them, which name records of the dropped Design
/// stream, are dropped alone (cadir-v11.md §3.4, W1 and W2).
#[test]
fn a_rewritten_design_replaces_the_decoded_names_of_the_entities_it_names() {
    let (_, mut decoded) = write(&sketch_and_extrude(blind(), false));
    let native = crate::test_support::native_fixture::f3d_native(&decoded);
    let tag = native
        .persistent_subentity_tags
        .first()
        .expect("a decoded face name")
        .id
        .clone();
    let link = native
        .persistent_design_links
        .first()
        .expect("a decoded body name")
        .id
        .clone();
    decoded.source = None;
    let (report, rewritten) = write(&decoded);
    let omitted = loss(&report, "export/native.records-omitted");
    assert!(
        omitted
            .iter()
            .all(|message| !message.contains("cannot write the document with them")),
        "{omitted:#?}"
    );
    for id in [&tag, &link] {
        assert!(
            omitted.iter().any(|message| message
                .contains("on an entity that the regenerated Design stream names")
                && message.contains(id.as_str())),
            "{id}: {omitted:#?}"
        );
    }
    let rewritten = crate::test_support::native_fixture::f3d_native(&rewritten);
    assert!(!rewritten.persistent_subentity_tags.is_empty());
    assert!(!rewritten.persistent_design_links.is_empty());
}

#[test]
fn an_extrude_design_charges_a_hidden_body_and_every_fixed_clock_table() {
    let mut ir = sketch_and_extrude(blind(), false);
    ir.geometry.bodies[0].visible = Some(false);
    let body = ir.geometry.bodies[0].id.to_string();
    let (report, decoded, bytes) = write_bytes(&ir);
    assert_eq!(
        kinds(&decoded),
        ["sketch", "extrude"],
        "{:#?}",
        report.losses
    );
    assert!(
        loss(&report, "export/value.unwritable")
            .iter()
            .any(|message| message.contains("as visible") && message.contains(&body)),
        "{:#?}",
        report.losses
    );
    let tables = fixed_clock_tables(&report, &bytes);
    // The component table, three of the sketch and six of the Extrude:
    // its scope, profile group, start record and profile selection, and
    // one of each owned parameter. The Base Feature tables 210 and 214
    // are not written.
    assert_eq!(tables.len(), 1 + 3 + 6, "{tables:?}");
    assert!(
        !tables.contains(&210) && !tables.contains(&214),
        "{tables:?}"
    );
}

#[test]
fn an_extrude_design_names_no_base_feature_in_its_notes() {
    let mut ir = sketch_and_extrude(blind(), false);
    let guid = "11111111-2222-3333-4444-555555555555";
    ir.model.appearances = vec![cadmpeg_ir::appearance::Appearance {
        id: cadmpeg_ir::ids::AppearanceId::mint("generated:test:appearance#0")
            .expect("identity grammar"),
        name: Some("Prism-Generated".into()),
        asset_guid: Some(guid.into()),
        library_id: None,
        visual_guid: Some(guid.into()),
        physical_token: Some("PrismMaterial-Generated".into()),
        schema: Some("GenericSchema".into()),
        category: Some("Plastic/Generated".into()),
        base_color: Some(
            cadmpeg_ir::topology::Color::new(0.15, 0.35, 0.75, 1.0).expect("valid color"),
        ),
        properties: std::collections::BTreeMap::from([(
            cadmpeg_core::nonblank_literal!("refraction_index"),
            cadmpeg_ir::scalar::FiniteReal::new(1.5).expect("finite scalar"),
        )]),
        textures: Vec::new(),
    }];
    let (report, decoded) = write(&ir);
    assert_eq!(
        kinds(&decoded),
        ["sketch", "extrude"],
        "{:#?}",
        report.losses
    );
    let messages = report
        .losses
        .iter()
        .map(|loss| loss.message.as_str())
        .collect::<Vec<_>>();
    // The appearance and Sketch-item notes, each of which named a Base
    // Feature in an Extrude design.
    for charged in [
        "the one Protein package its asset manager names",
        "record 199 (owner collection: the order of the Sketch and Extrude members)",
        "as the Extrude item tail)",
    ] {
        assert!(
            messages.iter().any(|message| message.contains(charged)),
            "{charged}: {messages:#?}"
        );
    }
    for message in messages {
        assert!(!message.contains("Base Feature"), "{message}");
    }
}

#[test]
fn an_extrude_design_with_workplane_items_names_no_base_feature_in_its_notes() {
    let mut ir = sketch_and_extrude(blind(), false);
    let mut top = Source::new(
        "top",
        unread(),
        frame([0.0, 0.0, 20.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
    );
    top.entity(
        "line",
        PlanarCurve::Line {
            start: point2(1.0, 1.0),
            end: point2(3.0, 2.0),
        },
        &[],
    );
    let top = top.add_to(&mut ir);
    let Some(Container::Ordered { members, .. }) = ir.design.containers.first_mut() else {
        panic!("the timeline");
    };
    // After the Extrude, before the datum plane that holds the current state.
    members.insert(2, Member::Feature(top));
    let (report, decoded) = write(&ir);
    assert!(kinds(&decoded).contains(&"extrude"), "{:#?}", report.losses);
    let messages = report
        .losses
        .iter()
        .map(|loss| loss.message.as_str())
        .collect::<Vec<_>>();
    // The WorkPlane note, whose header and item-tail entry named a Base
    // Feature in an Extrude design.
    let notes = messages
        .iter()
        .filter(|message| message.contains("writes the WorkPlane items"))
        .collect::<Vec<_>>();
    let [note] = notes.as_slice() else {
        panic!("one WorkPlane note: {messages:#?}");
    };
    for named in [
        "whose geometry item is the Extrude",
        "WorkPlane scope tails, placements and placement paths (evaluation epoch",
        "as the Extrude item tail)",
    ] {
        assert!(note.contains(named), "{named}: {note}");
    }
    for message in messages {
        assert!(!message.contains("Base Feature"), "{message}");
    }
}

#[test]
fn the_distance_is_an_owned_parameter_of_the_extrude() {
    let (_, decoded) = write(&sketch_and_extrude(blind(), false));
    let extrude = decoded_extrude(&decoded).id.clone();
    let owned = decoded.design.parameters.iter().filter(|parameter| matches!(&parameter.owner, Some(cadmpeg_ir::design::parameter::ParameterOwner::Feature(owner)) if *owner == extrude)).collect::<Vec<_>>();
    let depth = owned
        .iter()
        .find(|parameter| {
            parameter
                .name
                .as_ref()
                .is_some_and(|name| name.as_str() == "D1")
        })
        .unwrap_or_else(|| panic!("D1 is owned by the Extrude: {owned:#?}"));
    assert!(
        matches!(&depth.value, Some(ParameterValue::Number(value)) if (value.get() - SIDE).abs() <= TOLERANCE)
    );
    assert_eq!(owned.len(), 2, "{owned:#?}");
    let taper = owned
        .iter()
        .find(|parameter| parameter.id != depth.id)
        .expect("the taper");
    assert!(
        matches!(&taper.value, Some(ParameterValue::Number(value)) if value.get() == 0.0),
        "{taper:#?}"
    );
    assert!(decoded.design.parameters.iter().any(|parameter| parameter
        .name
        .as_ref()
        .is_some_and(|name| name.as_str() == "Width")
        && parameter.owner.is_none()));
}

/// The kind and comment of each parameter record of the archive `bytes`,
/// asserting that each is framed by the version of the type the
/// `MetaStream` registers for it (f3d.md §3.1): the eleven-byte header,
/// and the nine-byte expression trailer at version 7 or the ten-byte one at
/// version 8, whose last byte is the document flag.
pub(super) fn parameter_records(bytes: &[u8]) -> Vec<(String, String)> {
    let design = segment(bytes, "FusionDesignSegmentType1");
    let mut written = Vec::new();
    for (index, version) in design.records_of(super::super::types::PARAMETER.guid) {
        let record = design.record(index);
        let trailer = match version {
            7 => 9,
            8 => 10,
            other => panic!("parameter type version {other}"),
        };
        assert_eq!(&record[11..22], &[0; 11], "record {index}");
        assert!(u32_at(record, 22) <= 6, "record {index}");
        assert_eq!(record[26], 0, "record {index}");
        let (comment, at) = utf16_at(record, 27);
        let (owned, expression_at) = match record[at + 4] {
            0 => (false, at + 5),
            1 => {
                assert_eq!(&record[at + 13..at + 15], &[0; 2], "record {index}");
                (true, at + 15)
            }
            marker => panic!("record {index}: owner marker {marker}"),
        };
        let (_, end) = utf16_at(record, expression_at);
        let mut expected = vec![0; trailer];
        expected[trailer - 1] = u8::from(!owned);
        assert_eq!(&record[end..end + trailer], expected, "record {index}");
        let (kind, end) = utf16_at(record, end + trailer);
        assert_eq!(u32_at(record, end), 0, "record {index}: the text value");
        written.push((kind, comment));
    }
    written
}

#[test]
fn every_parameter_record_closes_with_the_trailer_of_its_type_version() {
    let mut ir = sketch_and_extrude(blind(), false);
    ir.design
        .parameters
        .iter_mut()
        .find(|parameter| parameter.id == parameter_id("width"))
        .expect("Width")
        .comment = Some("overall width".into());
    let (_, _, bytes) = write_bytes(&ir);
    let written = parameter_records(&bytes);
    for expected in [
        ("AlongDistance", ""),
        ("TaperAngle", ""),
        ("User Parameter", "overall width"),
    ] {
        assert!(
            written
                .iter()
                .any(|(kind, comment)| (kind.as_str(), comment.as_str()) == expected),
            "{expected:?} in {written:?}"
        );
    }
}

/// The user parameters and the Extrude's owned parameters store family
/// discriminator `6`, and the residual note names the value (DR-911).
#[test]
fn the_parameter_records_of_an_extrude_design_store_one_discriminator() {
    let (report, decoded, bytes) = write_bytes(&sketch_and_extrude(blind(), false));
    let design = segment(&bytes, "FusionDesignSegmentType1");
    let mut kinds = BTreeSet::new();
    for (index, _) in design.records_of(super::super::types::PARAMETER.guid) {
        let record = design.record(index);
        assert_eq!(u32_at(record, 22), 6, "record {index}");
        let (_, comment_end) = utf16_at(record, 27);
        let expression_at = comment_end + 4 + if record[comment_end + 4] == 0 { 1 } else { 11 };
        let (_, end) = utf16_at(record, expression_at);
        kinds.insert(utf16_at(record, end + 10).0);
    }
    assert!(kinds.contains("User Parameter"), "{kinds:?}");
    assert!(kinds.contains("AlongDistance"), "{kinds:?}");
    assert!(decoded.design.parameters.iter().any(|parameter| parameter
        .name
        .as_ref()
        .is_some_and(|name| name.as_str() == "Width")
        && parameter.owner.is_none()));
    let note = residual_note(&report, "user parameter", "one user-parameter note");
    assert!(
        note.contains("family discriminator 6") && note.contains("DR-911"),
        "{note}"
    );
}

#[test]
fn the_extrude_commits_the_head_state() {
    let (_, decoded) = write(&sketch_and_extrude(blind(), false));
    let [body] = decoded.geometry.bodies.as_slice() else {
        panic!("one body");
    };
    assert_eq!(
        decoded.design.scopes[0].current[0].bodies.as_slice(),
        std::slice::from_ref(&body.id)
    );
}

/// The plane of each decoded face: a point on it and its normal.
fn planes(decoded: &CadIr) -> Vec<(&cadmpeg_ir::ids::FaceId, [f64; 3], [f64; 3])> {
    decoded
        .geometry
        .faces
        .iter()
        .filter_map(|face| {
            let surface = decoded
                .geometry
                .surfaces
                .iter()
                .find(|surface| surface.id == face.surface)?;
            let Some(SolvedSurfaceGeometry::Plane(plane)) = surface.geometry.solved() else {
                return None;
            };
            let origin = plane.origin().get();
            let normal = plane.frame().axis().as_raw();
            Some((
                &face.id,
                [origin.x, origin.y, origin.z],
                [normal.x, normal.y, normal.z],
            ))
        })
        .collect()
}

#[test]
fn caps_and_sides_are_named_by_the_walk() {
    let (_, decoded) = write(&sketch_and_extrude(blind(), false));
    let native = crate::test_support::native_fixture::f3d_native(&decoded);
    let planes = planes(&decoded);
    // Token, the axis the face is normal to, and its offset along it: the
    // walk starts on l4 (the line written last, at x = 0) and runs
    // counterclockwise.
    let expected = [
        ("1", 2, 0.0),
        ("2", 2, SIDE),
        ("3", 0, 0.0),
        ("4", 1, 0.0),
        ("5", 0, SIDE),
        ("6", 1, SIDE),
    ];
    for (token, axis, offset) in expected {
        let tag = native
            .persistent_subentity_tags
            .iter()
            .find(|tag| tag.token.as_str() == token)
            .unwrap_or_else(|| panic!("token {token}: {:#?}", native.persistent_subentity_tags));
        assert_eq!(tag.design_references, [301], "token {token}");
        assert_eq!(tag.selector, 1, "token {token}");
        let cadmpeg_ir::attributes::AttributeTarget::Face(face) = &tag.target else {
            panic!("token {token} names a face");
        };
        let (_, origin, normal) = planes
            .iter()
            .find(|(id, _, _)| *id == face)
            .expect("a planar face");
        assert!(
            (normal[axis].abs() - 1.0).abs() <= TOLERANCE,
            "token {token}"
        );
        assert!((origin[axis] - offset).abs() <= TOLERANCE, "token {token}");
    }
    assert_eq!(native.persistent_subentity_tags.len(), 6);
    // The curve identities from 100: the origin point, p1 to p4, l1 to l4.
    let face_of = |coedge: &cadmpeg_ir::ids::CoedgeId| {
        let owner = &decoded
            .geometry
            .coedges
            .iter()
            .find(|candidate| &candidate.id == coedge)
            .expect("a coedge")
            .owner_loop;
        decoded
            .geometry
            .loops
            .iter()
            .find(|face_loop| &face_loop.id == owner)
            .map(|face_loop| face_loop.face.clone())
            .expect("a loop")
    };
    let token_of = |face: &cadmpeg_ir::ids::FaceId| {
        native
            .persistent_subentity_tags
            .iter()
            .find(|tag| tag.target == cadmpeg_ir::attributes::AttributeTarget::Face(face.clone()))
            .map(|tag| tag.token.as_str().to_owned())
            .expect("a named face")
    };
    assert_eq!(native.sketch_curve_links.len(), 8);
    let mut on_cap = 0;
    for link in &native.sketch_curve_links {
        let cadmpeg_ir::attributes::AttributeTarget::Coedge(coedge) = &link.target else {
            panic!("a link names a coedge");
        };
        let token = token_of(&face_of(coedge));
        if token == "1" {
            on_cap += 1;
            continue;
        }
        let expected = match token.as_str() {
            "3" => 108,
            "4" => 105,
            "5" => 106,
            "6" => 107,
            other => panic!("a link on face {other}"),
        };
        assert_eq!(link.sketch_curve_id, expected, "token {token}");
    }
    assert_eq!(on_cap, 4);
}

/// f3d.md §3.1, "Sketch links of the start cap": the sense of a link is
/// the traversal flag of its exterior loop entry. `l4` (identity 108) is
/// drawn against the ring, so its entry's flag is 1.
#[test]
fn a_cap_link_takes_the_traversal_flag_of_its_loop_entry() {
    let profile = square_drawn([false, false, false, true]);
    let (report, decoded) = write(&sketch_and_extrude_of(profile, blind(), false));
    assert_eq!(
        kinds(&decoded),
        ["sketch", "extrude"],
        "{:#?}",
        report.losses
    );
    let native = crate::test_support::native_fixture::f3d_native(&decoded);
    let mut senses = native
        .sketch_curve_links
        .iter()
        .map(|link| (link.sketch_curve_id, link.sense.map(i64::from)))
        .collect::<Vec<_>>();
    senses.sort_unstable();
    assert_eq!(
        senses,
        [
            (105, Some(0)),
            (105, Some(0)),
            (106, Some(0)),
            (106, Some(0)),
            (107, Some(0)),
            (107, Some(0)),
            (108, Some(1)),
            (108, Some(1)),
        ]
    );
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    super::u32_at(bytes, at)
}

fn u64_at(bytes: &[u8], at: usize) -> u64 {
    super::u64_at(bytes, at)
}

/// The record index a plain reference at `at` names.
fn reference_at(bytes: &[u8], at: usize) -> u64 {
    u64::from(u32_at(bytes, at + 1))
}

#[test]
fn the_records_follow_fusions_sketch_and_extrude_design() {
    let (_, _, bytes) = write_bytes(&sketch_and_extrude(blind(), false));
    let design = segment(&bytes, "FusionDesignSegmentType1");
    let timeline = design.record(207);
    assert_eq!(u32_at(timeline, 32), 2);
    let (sketch, scope) = (reference_at(timeline, 36), reference_at(timeline, 47));
    assert!(sketch > 224 && scope > sketch, "{sketch} {scope}");
    let (guid, version) = design.type_of(scope);
    assert!(guid.eq_ignore_ascii_case("DD405BC2-D673-44F0-8833-5CB2A1C186C7"));
    assert_eq!(version, 8);
    for absent in [209, 210, 211, 212, 213, 214, 223] {
        assert!(
            design.primary.iter().all(|(index, _)| *index != absent),
            "{absent}"
        );
    }
    // The browser node of the body names the Extrude scope after its GUID,
    // two flag bytes and the presentation owner.
    assert_eq!(reference_at(design.record(224), 110), scope);

    let table = design.record(203);
    assert_eq!(u32_at(table, 21), 2);
    assert_eq!(
        (u64_at(table, 25), u32_at(table, 33), u64_at(table, 37)),
        (sketch, 1, 300)
    );
    assert_eq!(
        (
            u64_at(table, 45),
            u32_at(table, 53),
            u64_at(table, 57),
            u64_at(table, 65)
        ),
        (scope, 2, 301, 302)
    );
    assert_eq!(u32_at(table, 73), 3);
    let pairs = (0..3)
        .map(|pair| (u64_at(table, 77 + 16 * pair), u64_at(table, 85 + 16 * pair)))
        .collect::<Vec<_>>();
    assert_eq!(pairs, [(300, sketch), (301, scope), (302, scope)]);

    // The scope's tail names its tracked-results table: four side entries
    // with keys 3 to 6, the body entry with key 7, next key 8.
    let frame = design.record(scope);
    let tracked = reference_at(frame, 349 + 19);
    let results = design.record(tracked);
    assert_eq!(u32_at(results, 21), 5);
    let keys = (0..5)
        .map(|entry| u64_at(results, 25 + 19 * entry + 11))
        .collect::<Vec<_>>();
    assert_eq!(keys, [3, 4, 5, 6, 7]);
    assert_eq!(u64_at(results, 25 + 19 * 5), 8);
    let body_entry = design.record(reference_at(results, 25 + 19 * 4));
    assert_eq!(u32_at(body_entry, 106), 4);
    assert_eq!(&body_entry[110..114], b"3456");
    // The tail: ordinal 1, preceding state 2; the current state 3 before
    // the family name.
    assert_eq!(u32_at(frame, 349), 1);
    assert_eq!(u32_at(frame, 349 + 31), 2);
    assert_eq!(u32_at(frame, 327), 3);

    let context = design.record(198);
    let mut at = 21 + 4 + 11 * usize::try_from(u32_at(context, 21)).expect("count");
    let counters = u32_at(context, at);
    at += 4;
    let mut names = Vec::new();
    for _ in 0..counters {
        let length = usize::try_from(u32_at(context, at)).expect("length");
        names.push((
            String::from_utf8(context[at + 4..at + 4 + length].to_vec()).expect("ASCII"),
            u64_at(context, at + 4 + length),
        ));
        at += 4 + length + 8;
    }
    assert_eq!(
        names,
        [
            ("DcExtrudeFeatureMetaType".to_owned(), 1),
            ("DcSketchMetaType".to_owned(), 1)
        ]
    );
    assert_eq!(u64_at(context, at), 2);
}

/// f3d.md §3.1, "Start record" and "Profile group": the record after each is
/// its record-timestamp table, and the record after that is its item-tail
/// companion. The group closes, and the decoded Extrude states every operand.
#[test]
fn the_profile_group_and_the_start_record_have_their_own_records_after_them() {
    let (_, decoded, bytes) = write_bytes(&sketch_and_extrude(blind(), false));
    let design = segment(&bytes, "FusionDesignSegmentType1");
    for guid in [
        "2CA5A1CD-C99B-4C9B-91AF-57989148E841",
        "0897AF07-EF1B-42E5-BDD9-1C746A085CBC",
    ] {
        let [(record, _)] = design.records_of(guid)[..] else {
            panic!("one record of type {guid}");
        };
        let table = design.type_of(record + 1).0;
        assert_eq!(table, "6CCF41D5-40BE-48ED-A834-18F3EAED6C57", "{guid}");
        let companion = design.type_of(record + 2).0;
        assert_eq!(companion, "5FBE538E-139B-46D4-BCAF-CC796D1E1F78", "{guid}");
    }
    let native = super::f3d_native(&decoded);
    assert_eq!(native.design_construction_operand_groups.len(), 1);
    assert!(native
        .design_parameter_scopes
        .iter()
        .all(|scope| scope.unclosed_construction_operand_groups.is_empty()));
    assert_eq!(decoded_extrude(&decoded).unstated, None);
}

#[test]
fn a_symmetric_extrude_is_written_in_the_base_feature() {
    let span = Span::Symmetric {
        amount: Some(Dimension::Parameter(parameter_id("d1"))),
        measure: Some(SymmetricMeasure::Total),
        limit: None,
    };
    let (report, decoded) = write(&sketch_and_extrude(span, false));
    assert_eq!(kinds(&decoded), ["sketch", "base"]);
    let missing = loss(&report, EVALUATION_MISSING).join("\n");
    assert!(
        missing.contains(EXTRUDE) && missing.contains("its extent is not one-sided blind"),
        "{missing}"
    );
}

#[test]
fn a_sketch_after_the_extrude_follows_it() {
    let (_, decoded, bytes) = write_bytes(&sketch_and_extrude(blind(), true));
    assert_eq!(kinds(&decoded), ["sketch", "extrude", "sketch"]);
    let design = segment(&bytes, "FusionDesignSegmentType1");
    let timeline = design.record(207);
    assert_eq!(u32_at(timeline, 32), 3);
    let scopes = (0..3)
        .map(|item| reference_at(timeline, 36 + 11 * item))
        .collect::<Vec<_>>();
    assert!(scopes[0] < scopes[1] && scopes[1] < scopes[2], "{scopes:?}");
    let table = design.record(203);
    let pairs_at = 25 + 20 + 28 + 20;
    assert_eq!(u32_at(table, pairs_at), 4);
    let pairs = (0..4)
        .map(|pair| {
            let at = pairs_at + 4 + 16 * pair;
            (u64_at(table, at), u64_at(table, at + 8))
        })
        .collect::<Vec<_>>();
    assert_eq!(
        pairs,
        [
            (300, scopes[0]),
            (301, scopes[1]),
            (302, scopes[1]),
            (303, scopes[2])
        ]
    );
}

/// A planned sketch on `XY` of `lines`, each from its first to its second
/// point, in cm.
fn planned<'a>(
    id: &'a FeatureId,
    sketch: &'a SketchId,
    lines: &[([f64; 2], [f64; 2])],
) -> PlannedSketch<'a> {
    let mut points = Vec::new();
    let mut curves = Vec::new();
    for (start, end) in lines {
        points.extend([*start, *end]);
        curves.push(PlannedCurve {
            geometry: CurveGeometry::Line {
                start: points.len() - 2,
                end: points.len() - 1,
            },
            construction: false,
        });
    }
    PlannedSketch {
        owner: id,
        kept: false,
        sketch,
        name: None,
        support: Support::Origin(OriginPlane::Xy),
        mirrored: false,
        points,
        curves,
        entities: std::collections::HashMap::new(),
        relations: Vec::new(),
        candidates: Vec::new(),
        dimensions: Vec::new(),
        losses: Vec::new(),
    }
}

fn entry(curve: usize, reversed: bool) -> LoopEntry {
    LoopEntry { curve, reversed }
}

/// Why a profile that nests loops that meet is refused.
pub(super) const NESTED_MEET: &str =
    "loops of the profile meet, and whether one bounds a hole in the other is not established";

/// A profile that picks the whole of `sketch`.
fn whole(sketch: &SketchId) -> Selection<Ordered> {
    design::picked(PickTarget::Sketch(sketch.clone()))
}

/// The loops of the whole of `sketch`, whose curves are also its source's.
fn loops(sketch: &PlannedSketch<'_>) -> Result<Vec<ProfileLoop>, &'static str> {
    let mm = |at: [f64; 2]| point2(at[0] * 10.0, at[1] * 10.0);
    let radius = |value: f64| PositiveLength::new(value * 10.0).expect("a radius");
    let entities = sketch
        .curves
        .iter()
        .enumerate()
        .map(|(index, curve)| SketchEntity {
            id: entity_id("planned", &index.to_string()),
            sketch: sketch.sketch.clone(),
            definition: EntityDefinition::Free(match curve.geometry {
                CurveGeometry::Line { start, end } => PlanarCurve::Line {
                    start: mm(sketch.points[start]),
                    end: mm(sketch.points[end]),
                },
                CurveGeometry::Arc {
                    center,
                    radius: size,
                    angles,
                    ..
                } => PlanarCurve::Arc {
                    center: mm(sketch.points[center]),
                    radius: radius(size),
                    start: Angle::new(angles[0]).expect("an angle"),
                    end: Angle::new(angles[1]).expect("an angle"),
                },
                CurveGeometry::Circle {
                    center,
                    radius: size,
                } => PlanarCurve::Circle {
                    center: mm(sketch.points[center]),
                    radius: radius(size),
                },
            }),
            roles: Vec::new(),
            construction: Some(curve.construction),
            centerline: None,
            native: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
            native_ref: None,
        })
        .collect::<Vec<SketchEntity<Planar>>>();
    let planned = PlannedSketch {
        points: sketch.points.clone(),
        curves: sketch.curves.clone(),
        entities: entities
            .iter()
            .enumerate()
            .map(|(index, entity)| (&entity.id, Entity::Curve(index)))
            .collect(),
        relations: Vec::new(),
        candidates: Vec::new(),
        dimensions: Vec::new(),
        losses: Vec::new(),
        owner: sketch.owner,
        kept: sketch.kept,
        sketch: sketch.sketch,
        name: sketch.name,
        support: sketch.support,
        mirrored: sketch.mirrored,
    };
    let arrangement = Arrangement::new(&entities, sketch.sketch)?;
    let regions = arrangement.taken(&whole(sketch.sketch))?;
    Ok(profile(&planned, &arrangement, &regions)?.loops)
}

/// The one loop of `sketch`'s profile.
fn ring(sketch: &PlannedSketch<'_>) -> Result<Vec<LoopEntry>, &'static str> {
    match loops(sketch)?.as_slice() {
        [ProfileLoop {
            exterior: true,
            entries,
        }] => Ok(entries.clone()),
        other => panic!("one exterior loop: {other:?}"),
    }
}

#[test]
fn the_walk_starts_at_the_last_line_and_runs_counterclockwise() {
    let id = feature_id("walk");
    let sketch = sketch_id("walk");
    let (a, b, c, d) = ([0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]);
    let counterclockwise = planned(&id, &sketch, &[(a, b), (b, c), (c, d), (d, a)]);
    assert_eq!(
        ring(&counterclockwise),
        Ok(vec![
            entry(3, false),
            entry(0, false),
            entry(1, false),
            entry(2, false)
        ])
    );
    // The last line drawn against the ring: token 3 is the line after it.
    let last_reversed = planned(&id, &sketch, &[(a, b), (b, c), (c, d), (a, d)]);
    assert_eq!(
        ring(&last_reversed),
        Ok(vec![
            entry(0, false),
            entry(1, false),
            entry(2, false),
            entry(3, true)
        ])
    );
    // Drawn clockwise: the ring runs every line from its end.
    let clockwise = planned(&id, &sketch, &[(a, d), (d, c), (c, b), (b, a)]);
    assert_eq!(
        ring(&clockwise),
        Ok(vec![
            entry(2, true),
            entry(1, true),
            entry(0, true),
            entry(3, true)
        ])
    );
    let open = planned(&id, &sketch, &[(a, b), (b, c), (c, d)]);
    assert!(ring(&open).is_err());
    let circle = PlannedSketch {
        owner: &id,
        kept: false,
        sketch: &sketch,
        name: None,
        support: Support::Origin(OriginPlane::Xy),
        mirrored: false,
        points: vec![[0.0, 0.0]],
        curves: vec![PlannedCurve {
            geometry: CurveGeometry::Circle {
                center: 0,
                radius: 1.0,
            },
            construction: false,
        }],
        entities: std::collections::HashMap::new(),
        relations: Vec::new(),
        candidates: Vec::new(),
        dimensions: Vec::new(),
        losses: Vec::new(),
    };
    assert_eq!(ring(&circle), Ok(vec![entry(0, false)]));
}

#[test]
fn a_failure_in_the_extrude_records_keeps_the_sketches_and_the_base_feature() {
    let _failing = super::fail_records([EXTRUDE]);
    let (report, decoded) = write(&sketch_and_extrude(blind(), false));
    assert_eq!(kinds(&decoded), ["sketch", "base"], "{:#?}", report.losses);
    let missing = loss(&report, EVALUATION_MISSING).join("\n");
    assert!(
        missing.contains(&format!(
            "{EXTRUDE} (the Base Feature holds it: the writer cannot write its records (not implemented yet: a test failure of the records of {EXTRUDE})"
        )),
        "{missing}"
    );
}

/// The timeline context value of the written `bytes`.
fn context_value(bytes: &[u8]) -> u64 {
    let design = segment(bytes, "FusionDesignSegmentType1");
    let context = design.record(198);
    let mut at = 21 + 4 + 11 * usize::try_from(u32_at(context, 21)).expect("count");
    let counters = u32_at(context, at);
    at += 4;
    for _ in 0..counters {
        at += 4 + usize::try_from(u32_at(context, at)).expect("length") + 8;
    }
    u64_at(context, at)
}

/// [`sketch_and_extrude`] with a literal depth and no user parameter,
/// whose profile dimensions `p1` to `p2` with `value`; `edge` is the
/// design's one parameter where given.
fn dimensioned_profile(value: Dimension<Length>, edge: Option<DesignParameter>) -> CadIr {
    let mut profile = square();
    let relation = SketchRelation::Distance {
        a: profile.operand("p1"),
        b: profile.operand("p2"),
        along: Some(DistanceAxis::Aligned),
        doubled: None,
        value,
    };
    profile.constraint("edge", relation);
    let depth = Span::Between {
        start: Box::new(Limit::AtOrigin),
        end: Box::new(Limit::Amount(Dimension::Literal(
            Length::new(SIDE).expect("a length"),
        ))),
    };
    let mut ir = sketch_and_extrude_of(profile, depth, false);
    ir.design.parameters.clear();
    ir.design.parameters.extend(edge);
    ir
}

/// The `export/record.residual-unavailable` notes of `report` that name
/// the timeline context.
fn context_notes(report: &cadmpeg_ir::report::export::ExportReport) -> Vec<&str> {
    loss(report, "export/record.residual-unavailable")
        .into_iter()
        .filter(|message| message.contains("timeline context"))
        .collect()
}

#[test]
fn a_design_of_d_names_writes_the_stated_context_value_without_a_loss() {
    let ir = dimensioned_profile(
        Dimension::Literal(Length::new(SIDE).expect("a length")),
        None,
    );
    let (report, decoded, bytes) = write_bytes(&ir);
    assert_eq!(
        kinds(&decoded),
        ["sketch", "extrude"],
        "{:#?}",
        report.losses
    );
    let mut names = decoded
        .design
        .parameters
        .iter()
        .filter_map(|parameter| {
            parameter
                .name
                .as_ref()
                .map(cadmpeg_core::text::NonBlankString::as_str)
        })
        .collect::<Vec<_>>();
    names.sort_unstable();
    assert_eq!(names, ["d1", "d2", "d3"]);
    assert_eq!(context_value(&bytes), 3);
    let notes = context_notes(&report);
    assert!(notes.is_empty(), "{notes:#?}");
}

#[test]
fn a_renamed_dimension_parameter_charges_the_chosen_context_value() {
    let edge = parameter(
        "edge",
        "Edge",
        neutral(number(SIDE, Some(UnitSymbol::Mm))),
        Some(SIDE),
    );
    let ir = dimensioned_profile(Dimension::Parameter(parameter_id("edge")), Some(edge));
    let (report, decoded, bytes) = write_bytes(&ir);
    assert_eq!(
        kinds(&decoded),
        ["sketch", "extrude"],
        "{:#?}",
        report.losses
    );
    assert!(decoded.design.parameters.iter().any(|parameter| parameter
        .name
        .as_ref()
        .is_some_and(|name| name.as_str() == "Edge")
        && parameter.owner.is_some()));
    assert_eq!(context_value(&bytes), 3);
    let notes = context_notes(&report);
    let [note] = notes.as_slice() else {
        panic!("one context note: {notes:#?}");
    };
    for named in [
        "record 198 (timeline context: context value 3, the largest source ordinal of an owned parameter",
        "parameters not named d<n>: Edge",
        "DR-882",
    ] {
        assert!(note.contains(named), "{named}: {note}");
    }
}

#[test]
fn an_extrude_of_a_sketch_on_a_construction_plane_stays_in_the_base_feature() {
    let mut ir = sketch_and_extrude(blind(), false);
    let profile = ir
        .design
        .sketches
        .iter_mut()
        .find(|sketch| sketch.id == sketch_id("profile"))
        .expect("the profile sketch");
    profile.plane = SketchPlane::Placed(Box::new(Construction {
        inputs: vec![unread()],
        resolved: Some(frame([0.0, 0.0, 5.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0])),
        after: Vec::new(),
        solution: None,
        mode: None,
        resolved_in: std::collections::BTreeMap::new(),
    }));
    let (report, decoded) = write(&ir);
    assert_eq!(kinds(&decoded), ["sketch", "base"]);
    let missing = loss(&report, EVALUATION_MISSING).join("\n");
    assert!(
        missing.contains(EXTRUDE) && missing.contains("its sketch lies on a construction plane"),
        "{missing}"
    );
}
