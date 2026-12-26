// SPDX-License-Identifier: Apache-2.0

use super::aspect::SelectedTargets;
use super::{characteristic, Source, Transfer};
use crate::decode::ModelingGraphScope;
use crate::native::named_records::NamedRecords;
use crate::native::CatiaNative;
use crate::test_support::test_feature_tree::{named_stream, NamedEntity, Property};
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::pmi::modifiers::{DatumModifier, DefinedAreaUnit, ToleranceModifier};
use cadmpeg_ir::pmi::zones::ToleranceZoneForm;
use cadmpeg_ir::pmi::{GeometricToleranceKind, PmiDefinition, PmiTarget, PresentationForm};
use cadmpeg_ir::topology::Unstated;
use cadmpeg_ir::Exactness;

const VALUE_TOLERANCE: f64 = 1.0e-12;
const CATALOG: &[&str] = &[
    "CATCatalogManager",
    "catalogManager",
    "catalogLinks",
    "",
    "tolerance",
    "CATTPSToleranceWithDRF",
    "TolBloc",
    "CATTPSToleranceData",
    "TolWiDRF",
    "CATTPSToleranceWiDRFData",
    "LENGTH",
    "TolNumValue",
    "String",
    "TolTabValue",
    "frame",
    "CATTPSReferenceFrame",
    "FrameBloc",
    "CATTPSFrameData",
    "datum",
    "CATTPSDatum",
    "LabelBloc",
    "CATTPSCkeData",
    "Label",
    "TTRSBloc",
    "CATTPSTTRSData",
    "aspect",
    "CATMmrTTRS",
    "A",
    "B",
    "C",
    "RefTolNumValue",
    "RefTolTabValue",
    "blob",
    "blob-data",
    ".005/.25X.25",
    "AnnotBloc",
    "CATTPSAnnotDataUpgrade01",
    "component",
    "CATMmrRGE",
    "Components",
    "RGESpecObject",
    "AgregatedGeom",
    "RGEComponent",
    "UnitBasisBloc",
    "CATTPSTolUnitBasisData",
    "ResNumValue",
    "ResTabValue",
    "UnitBasisLength1",
    "UnitBasisLength2",
    "ShiftedProfBloc",
    "CATTPSShiftedProfData",
    "ProfNumValue",
];

fn selector(name: &str, compact: bool) -> Vec<u8> {
    let index = CATALOG
        .iter()
        .position(|value| *value == name)
        .expect("fixture catalog entry");
    if compact {
        vec![u8::try_from(index + 0x34).expect("small catalog")]
    } else {
        let mut bytes = vec![0x32];
        bytes.extend(
            u32::try_from(index + 1)
                .expect("small catalog")
                .to_le_bytes(),
        );
        bytes
    }
}

fn reference(value: u32, wide: bool) -> Vec<u8> {
    if wide {
        let mut bytes = vec![0x80];
        bytes.extend(value.to_le_bytes());
        bytes
    } else if value <= 79 {
        vec![u8::try_from(value + 0x81).expect("small reference")]
    } else {
        vec![
            u8::try_from(value / 256 + 0xd1).expect("paged reference"),
            u8::try_from(value % 256).expect("low reference"),
        ]
    }
}

fn frame(marker: u8, body: Vec<u8>) -> Vec<u8> {
    let mut bytes = vec![0x7c, marker];
    bytes.extend(
        u32::try_from(body.len() + 6)
            .expect("bounded fixture frame")
            .to_le_bytes(),
    );
    bytes.extend(body);
    bytes
}

fn key(id: u32) -> u32 {
    0x1122_0000 + id
}

#[derive(Clone, Copy)]
enum FixtureCase {
    Valid,
    WrongOwner,
    WrongMainKey,
    AspectMainKey,
    AbsentAspectMainKey,
    DuplicateField,
    CommonDatums,
    MalformedTransition,
    InstanceBlobDecoy,
    NegativeMain,
    SecondaryFrameKey,
    UnrelatedSecondaryKey,
    MalformedSecondaryKey,
    Tabulated,
    NullTarget,
    AmbiguousTargets,
    MultipleTargets,
    UnsupportedLastDatum,
    KeylessMain,
    AmbiguousSecondaryKey,
    UnresolvableSecondaryMember,
    MissingSecondaryField,
    RepeatedSecondaryField,
}

#[derive(Clone, Copy)]
struct Options {
    case: FixtureCase,
    base: u32,
    wide: bool,
    compact_schema: bool,
    subtype: u32,
    secondary: u32,
    main_literal: Option<u8>,
    secondary_literal: Option<u8>,
    trailer: u8,
    magnitude_trailer: Option<u8>,
    definition_end: u8,
    main_value: f64,
    material: u32,
    /// The control frame that the tolerance links.
    link: Option<u32>,
    /// The shape of the unit basis.
    unit_basis: Option<u32>,
    displacement: Option<f64>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            case: FixtureCase::Valid,
            base: 0,
            wide: false,
            compact_schema: true,
            subtype: 6,
            secondary: 0,
            main_literal: None,
            secondary_literal: None,
            trailer: 0x92,
            magnitude_trailer: None,
            definition_end: 0x81,
            main_value: 0.762,
            material: 0,
            link: None,
            unit_basis: None,
            displacement: None,
        }
    }
}

fn field_pair(names: [&str; 2], options: Options) -> Vec<u8> {
    names
        .into_iter()
        .flat_map(|name| selector(name, options.compact_schema))
        .collect()
}

fn scalar_declaration(
    names: [&str; 2],
    values: &[u32],
    stored_key: Option<u32>,
    options: Options,
) -> Vec<u8> {
    let mut bytes = field_pair(names, options);
    bytes.push(u8::try_from(values.len() + 0x81).expect("small scalar vector"));
    for value in values {
        bytes.extend(reference(*value, options.wide));
    }
    bytes.extend([
        0x81,
        0x81,
        0x81,
        0x81,
        0x81,
        if names[0] == "FrameBloc" { 2 } else { 0x12 },
        0xd5,
        0,
        0x82,
        0x82,
    ]);
    match stored_key {
        Some(stored_key) => {
            bytes.push(0x80);
            bytes.extend(stored_key.to_le_bytes());
        }
        None => bytes.push(0x81),
    }
    bytes
}

fn inline_entity(id: u32, names: [&str; 2], declarations: Vec<u8>, options: Options) -> Vec<u8> {
    let mut bytes = vec![3];
    bytes.extend(field_pair(names, options));
    bytes.push(0xea);
    bytes.extend(id.to_le_bytes());
    bytes.extend([0x81, 0x80]);
    bytes.extend(key(id).to_le_bytes());
    bytes.extend([0, 0x89, 0x80]);
    bytes.extend(123_u32.to_le_bytes());
    bytes.push(0x4e);
    bytes.extend(declarations);
    bytes
}

fn instance(fields: Vec<u8>, count: u8) -> Vec<u8> {
    let mut bytes = vec![0x10, 0x96, 0x81 + count];
    bytes.extend(fields);
    bytes
}

fn instance_field(
    names: [&str; 2],
    references: &[Option<u32>],
    parameters: &[Option<u32>],
    options: Options,
) -> Vec<u8> {
    let mut bytes = field_pair(names, options);
    for group in [references, parameters] {
        bytes.push(u8::try_from(group.len() + 0x81).expect("small reference group"));
        for value in group {
            if let Some(value) = value {
                bytes.extend(reference(*value, options.wide));
            } else {
                bytes.push(0xfe);
            }
        }
    }
    bytes.push(u8::from(!references.is_empty()) * 2 + u8::from(!parameters.is_empty()) * 4);
    bytes
}

fn primitive(
    id: u32,
    owner: u32,
    role: &str,
    value: Option<f64>,
    label: Option<&str>,
    options: Options,
) -> (Vec<u8>, Vec<u8>) {
    let kind = if value.is_some() { "LENGTH" } else { "String" };
    let mut definition = vec![0, 0];
    definition.extend(field_pair([kind, role], options));
    definition.push(0xea);
    definition.extend(id.to_le_bytes());
    for word in [key(id), 0] {
        definition.push(0x80);
        definition.extend(word.to_le_bytes());
    }
    definition.extend([options.definition_end, 3, 0x91]);
    let mut entity = vec![2];
    entity.extend(frame(6, definition));
    entity.extend(frame(7, vec![0xfe]));
    entity.extend([
        0x84,
        if value.is_some() { 0x96 } else { 0x93 },
        if label.is_some() || value.is_some() {
            0x82
        } else {
            0x81
        },
    ]);
    entity.extend(selector(kind, options.compact_schema));
    let literal = match role {
        "TolNumValue" => options.main_literal,
        "RefTolNumValue" => options.secondary_literal,
        _ => None,
    };
    if let Some(literal) = literal {
        entity.push(literal);
    } else if let Some(value) = value {
        entity.push(0xe6);
        entity.extend(value.to_le_bytes());
    } else if let Some(label) = label {
        entity.extend(selector(label, false));
    } else {
        entity.push(0x37);
    }
    let trailer = if value.is_some() {
        options.magnitude_trailer.unwrap_or(options.trailer)
    } else {
        options.trailer
    };
    entity.extend([0x81, trailer]);
    let mut object = vec![0x14, 1, 0x91];
    object.extend(reference(owner, options.wide));
    object.extend(frame(0x0a, vec![0xfe]));
    (entity, object)
}

fn fixture(options: Options) -> Vec<u8> {
    stream(source_records(options))
}

/// The entity and the object of each source record. The record at `n` has the
/// identity `n + 1`.
fn source_records(options: Options) -> Vec<(Vec<u8>, Vec<u8>)> {
    let id = |value| options.base + value;
    let mut declarations = scalar_declaration(
        ["TolBloc", "CATTPSToleranceData"],
        &[options.subtype, 0, options.material, 1, 9],
        (!matches!(options.case, FixtureCase::KeylessMain)).then(|| {
            key(id(match options.case {
                FixtureCase::WrongMainKey => 3,
                FixtureCase::AspectMainKey | FixtureCase::AbsentAspectMainKey => 11,
                _ => 2,
            }))
        }),
        options,
    );
    let mut secondary_declaration = scalar_declaration(
        ["TolWiDRF", "CATTPSToleranceWiDRFData"],
        &[0, options.secondary, 0, 0],
        Some(key(id(
            if matches!(options.case, FixtureCase::UnrelatedSecondaryKey) {
                11
            } else if matches!(options.case, FixtureCase::SecondaryFrameKey) {
                4
            } else {
                12
            },
        ))),
        options,
    );
    if matches!(options.case, FixtureCase::MalformedSecondaryKey) {
        let at = secondary_declaration.len() - 5;
        secondary_declaration[at] = 0x7f;
    }
    if !matches!(options.case, FixtureCase::MissingSecondaryField) {
        declarations.extend(secondary_declaration);
    }
    if let Some(shape) = options.unit_basis {
        let names = ["UnitBasisBloc", "CATTPSTolUnitBasisData"];
        declarations.extend(scalar_declaration(names, &[0, shape], None, options));
    }
    if options.displacement.is_some() {
        let names = ["ShiftedProfBloc", "CATTPSShiftedProfData"];
        declarations.extend(scalar_declaration(names, &[0], None, options));
    }
    let tol = instance_field(
        ["TolBloc", "CATTPSToleranceData"],
        &[
            matches!(options.case, FixtureCase::AspectMainKey).then(|| id(11)),
            None,
            None,
        ],
        &[Some(id(2)), Some(id(3))],
        options,
    );
    let target_refs = match options.case {
        FixtureCase::NullTarget => vec![None],
        FixtureCase::AmbiguousTargets => vec![Some(id(11)), Some(id(999))],
        FixtureCase::MultipleTargets => vec![Some(id(11)), Some(id(14))],
        _ => vec![Some(id(11))],
    };
    let mut fields = Vec::new();
    if let Some(link) = options.link {
        fields.extend(field_pair(
            ["AnnotBloc", "CATTPSAnnotDataUpgrade01"],
            options,
        ));
        let link = super::control_frame::tests::link(link);
        fields.extend([0x82, 0xe5]);
        fields.extend(u32::try_from(link.len()).expect("small link").to_le_bytes());
        fields.extend(link);
        fields.extend([0x81, 0x81, 2]);
    }
    fields.extend(instance_field(
        ["TTRSBloc", "CATTPSTTRSData"],
        &target_refs,
        &[],
        options,
    ));
    if matches!(options.case, FixtureCase::InstanceBlobDecoy) {
        fields.extend(field_pair(["blob", "blob-data"], options));
        fields.extend([0x82, 0xe5]);
        fields.extend(u32::try_from(tol.len()).expect("small blob").to_le_bytes());
        fields.extend(&tol);
        fields.extend([0x81, 0x81, 2]);
    }
    fields.extend(&tol);
    if matches!(options.case, FixtureCase::DuplicateField) {
        fields.extend(tol);
    }
    let with_drf = instance_field(
        ["TolWiDRF", "CATTPSToleranceWiDRFData"],
        &[Some(id(4))],
        &[
            Some(id(12)),
            Some(id(13)),
            matches!(options.case, FixtureCase::UnresolvableSecondaryMember).then(|| id(999)),
            None,
        ],
        options,
    );
    let with_drf_fields = match options.case {
        FixtureCase::MissingSecondaryField => 0,
        FixtureCase::RepeatedSecondaryField => 2,
        _ => 1,
    };
    for _ in 0..with_drf_fields {
        fields.extend(&with_drf);
    }
    if options.unit_basis.is_some() {
        fields.extend(instance_field(
            ["UnitBasisBloc", "CATTPSTolUnitBasisData"],
            &[],
            &[14, 15, 16, 17].map(|parameter| Some(id(parameter))),
            options,
        ));
    }
    if options.displacement.is_some() {
        fields.extend(instance_field(
            ["ShiftedProfBloc", "CATTPSShiftedProfData"],
            &[],
            &[Some(id(18)), None],
            options,
        ));
    }
    let mut records = vec![(
        inline_entity(
            id(1),
            ["tolerance", "CATTPSToleranceWithDRF"],
            declarations,
            options,
        ),
        instance(
            fields,
            2 + with_drf_fields
                + u8::from(options.link.is_some())
                + u8::from(options.unit_basis.is_some())
                + u8::from(options.displacement.is_some())
                + u8::from(matches!(options.case, FixtureCase::InstanceBlobDecoy))
                + u8::from(matches!(options.case, FixtureCase::DuplicateField)),
        ),
    )];
    records.push(primitive(
        id(2),
        id(if matches!(options.case, FixtureCase::WrongOwner) {
            4
        } else {
            1
        }),
        "TolNumValue",
        Some(if matches!(options.case, FixtureCase::NegativeMain) {
            -0.762
        } else {
            options.main_value
        }),
        None,
        options,
    ));
    records.push(primitive(
        id(3),
        id(1),
        "TolTabValue",
        None,
        matches!(options.case, FixtureCase::Tabulated).then_some(".005/.25X.25"),
        options,
    ));
    let transitions = [
        1,
        if matches!(options.case, FixtureCase::MalformedTransition) {
            3
        } else if matches!(options.case, FixtureCase::CommonDatums) {
            2
        } else {
            1
        },
    ];
    let mut frame_entity = inline_entity(
        id(4),
        ["frame", "CATTPSReferenceFrame"],
        scalar_declaration(
            ["FrameBloc", "CATTPSFrameData"],
            &transitions,
            Some(key(id(10))),
            options,
        ),
        options,
    );
    if matches!(options.case, FixtureCase::AmbiguousSecondaryKey) {
        let mut header = vec![0xea];
        header.extend(id(4).to_le_bytes());
        header.extend([0x81, 0x80]);
        let at = frame_entity
            .windows(header.len())
            .position(|window| window == header.as_slice())
            .expect("frame identity header")
            + header.len();
        frame_entity[at..at + 4].copy_from_slice(&key(id(12)).to_le_bytes());
    }
    records.push((
        frame_entity,
        instance(
            instance_field(
                ["FrameBloc", "CATTPSFrameData"],
                &[Some(id(5)), Some(id(7)), Some(id(9))],
                &[],
                options,
            ),
            1,
        ),
    ));
    for (datum, label) in [(5, "A"), (7, "B"), (9, "C")] {
        let mut fields = instance_field(
            ["TTRSBloc", "CATTPSTTRSData"],
            &[Some(id(11))],
            &[],
            options,
        );
        fields.extend(instance_field(
            ["LabelBloc", "CATTPSCkeData"],
            &[],
            &[Some(id(datum + 1))],
            options,
        ));
        records.push((
            inline_entity(id(datum), ["datum", "CATTPSDatum"], Vec::new(), options),
            instance(fields, 2),
        ));
        records.push(primitive(
            id(datum + 1),
            id(datum),
            if datum == 9 && matches!(options.case, FixtureCase::UnsupportedLastDatum) {
                "TolTabValue"
            } else {
                "Label"
            },
            None,
            Some(label),
            options,
        ));
    }
    records.push((
        inline_entity(id(11), ["aspect", "CATMmrTTRS"], Vec::new(), options),
        instance(Vec::new(), 0),
    ));
    records.push(primitive(
        id(12),
        id(1),
        "RefTolNumValue",
        Some(if options.secondary > 0 { 0.127 } else { 0.05 }),
        None,
        options,
    ));
    records.push(primitive(
        id(13),
        id(1),
        "RefTolTabValue",
        None,
        None,
        options,
    ));
    if matches!(options.case, FixtureCase::MultipleTargets) {
        records.push((
            inline_entity(id(14), ["aspect", "CATMmrTTRS"], Vec::new(), options),
            instance(Vec::new(), 0),
        ));
    }
    if options.unit_basis.is_some() || options.displacement.is_some() {
        for (parameter, role, value) in [
            (14, "ResNumValue", Some(0.05)),
            (15, "ResTabValue", None),
            (16, "UnitBasisLength1", Some(6.35)),
            (17, "UnitBasisLength2", Some(12.7)),
            (
                18,
                "ProfNumValue",
                Some(options.displacement.unwrap_or(0.0)),
            ),
        ] {
            let parameter = id(parameter);
            records.push(primitive(parameter, id(1), role, value, None, options));
        }
    }
    records
}

fn stream(records: Vec<(Vec<u8>, Vec<u8>)>) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut objects = Vec::new();
    for (entity, object) in records {
        bytes.extend(frame(5, entity));
        objects.extend(frame(9, object));
    }
    bytes.push(0xde);
    bytes.extend(frame(8, objects));
    let mut catalog = vec![u8::try_from(CATALOG.len() + 0x81).expect("small catalog")];
    for value in CATALOG {
        catalog.push(u8::try_from(value.len() + 1).expect("short catalog entry"));
        catalog.extend(value.as_bytes());
    }
    bytes.extend(frame(2, catalog));
    bytes
}

fn decode_one_secondary(case: FixtureCase) -> super::Transfer {
    decode(&fixture(Options {
        secondary: 1,
        case,
        ..Options::default()
    }))
    .1
}

#[track_caller]
fn assert_system_without_magnitude(ir: &CadIr) {
    assert!(ir.model.pmi.iter().any(|p| matches!(
        &p.definition,
        PmiDefinition::GeometricTolerance {
            magnitude: None,
            datum_system: Some(_),
            ..
        }
    )));
}

#[track_caller]
fn assert_transfer_withholds_all(bytes: &[u8], native: &CatiaNative, scope: &ModelingGraphScope) {
    let mut ir = CadIr::empty();
    let mut annotations = cadmpeg_ir::AnnotationBuilder::new();
    let stats = crate::test_support::with_service_context(|ctx| {
        transfer(
            ctx,
            View::over_retained(bytes),
            &mut ir,
            &mut annotations,
            native,
            scope,
        )
        .expect("transfer the withheld source")
    });
    assert_eq!(stats.annotations, 0);
    assert!(ir.model.pmi.is_empty());
}

/// Transfers a part without current geometry and without a drawing container.
fn transfer(
    ctx: &DecodeContext<'_>,
    source: View<'_>,
    ir: &mut CadIr,
    annotations: &mut cadmpeg_ir::AnnotationBuilder,
    native: &CatiaNative,
    scope: &ModelingGraphScope,
) -> Result<Transfer, CodecError> {
    super::transfer(
        ctx,
        source,
        ir,
        annotations,
        &Source {
            native,
            named: &NamedRecords::new(&[], native),
            scope,
            targets: &SelectedTargets::default(),
        },
    )
}

/// Transfers a part with the current geometry `targets` and the drawing
/// container `drawing`.
fn decode_with(bytes: &[u8], targets: &SelectedTargets, drawing: &[u8]) -> (CadIr, Transfer) {
    let native = CatiaNative::decode_with_record_ranges(bytes, &[]);
    let drawn = CatiaNative::decode(drawing);
    let mut ir = CadIr::empty();
    let mut annotations = cadmpeg_ir::AnnotationBuilder::new();
    let stats = crate::test_support::with_service_context(|ctx| {
        super::transfer(
            ctx,
            View::over_retained(bytes),
            &mut ir,
            &mut annotations,
            &Source {
                native: &native,
                named: &NamedRecords::new(drawing, &drawn),
                scope: &ModelingGraphScope::Unscoped,
                targets,
            },
        )
        .expect("source-bound PMI")
    });
    (ir, stats)
}

fn decode(bytes: &[u8]) -> (CadIr, super::Transfer) {
    let native = CatiaNative::decode_with_record_ranges(bytes, &[]);
    let before = native.clone();
    let mut ir = CadIr::empty();
    let mut annotations = cadmpeg_ir::AnnotationBuilder::new();
    let stats = crate::test_support::with_service_context(|ctx| {
        transfer(
            ctx,
            View::over_retained(bytes),
            &mut ir,
            &mut annotations,
            &native,
            &ModelingGraphScope::Unscoped,
        )
        .expect("source-bound PMI")
    });
    assert_eq!(native, before);
    (ir, stats)
}

fn stated(magnitude: Option<&cadmpeg_ir::pmi::PmiMagnitude>) -> Option<f64> {
    magnitude.map(|magnitude| magnitude.get().value.get())
}

fn first_magnitude(ir: &CadIr) -> Option<f64> {
    ir.model.pmi.iter().find_map(|p| match &p.definition {
        PmiDefinition::GeometricTolerance { magnitude, .. } => stated(magnitude.as_ref()),
        _ => None,
    })
}

#[test]
fn transfers_length_magnitude_ordered_datums_and_source_aspect_across_encodings() {
    for (base, wide, compact_schema) in
        [(0, false, true), (256, false, false), (20_000, true, true)]
    {
        let bytes = fixture(Options {
            base,
            wide,
            compact_schema,
            ..Options::default()
        });
        let (ir, stats) = decode(&bytes);
        assert_eq!(stats.main_tolerances, 1);
        assert_eq!(stats.secondary_tolerances, 0);
        let annotation = ir
            .model
            .pmi
            .iter()
            .find(|p| matches!(p.definition, PmiDefinition::GeometricTolerance { .. }))
            .expect("geometric tolerance");
        let PmiDefinition::GeometricTolerance {
            tolerance,
            magnitude,
            datum_system: Some(system),
            ..
        } = &annotation.definition
        else {
            panic!("tolerance with datum system");
        };
        assert_eq!(tolerance, &GeometricToleranceKind::Parallelism);
        assert!((stated(magnitude.as_ref()).expect("magnitude") - 0.762).abs() < VALUE_TOLERANCE);
        let native = CatiaNative::decode_with_record_ranges(&bytes, &[]);
        let expected_source_id = native
            .entity_records
            .iter()
            .find(|record| record.entity_id == base + 11)
            .expect("selected source TTRS")
            .id
            .as_str();
        assert!(matches!(
            annotation.targets.as_slice(),
            [target] if target.entity.unresolved_text() == Some(expected_source_id)
        ));
        assert_eq!(stats.unresolved_bindings, 4);
        assert_eq!(stats.unresolved_target_bindings, 0);
        let system = ir
            .model
            .pmi
            .iter()
            .find(|p| &p.id == system)
            .expect("emitted system");
        let PmiDefinition::DatumSystem { references } = &system.definition else {
            panic!("datum system");
        };
        let labels = references
            .as_slice()
            .iter()
            .map(|r| {
                let datum = ir
                    .model
                    .pmi
                    .iter()
                    .find(|p| p.id == r.datum)
                    .expect("datum");
                let PmiDefinition::Datum {
                    identification: Some(identification),
                } = &datum.definition
                else {
                    panic!("datum definition");
                };
                (identification.as_str(), r.precedence.get())
            })
            .collect::<Vec<_>>();
        assert_eq!(labels, [("A", 1), ("B", 2), ("C", 3)]);
    }
}

#[test]
fn active_secondary_reuses_source_target_and_inactive_defaults_stay_native() {
    for active in [0, 1, 3] {
        let (ir, stats) = decode(&fixture(Options {
            subtype: 22,
            secondary: active,
            ..Options::default()
        }));
        assert_eq!(stats.main_tolerances, 1);
        assert_eq!(stats.secondary_tolerances, usize::from(active > 0));
        assert_eq!(stats.unresolved_composite_links, 0);
        let tolerances = ir
            .model
            .pmi
            .iter()
            .filter(|p| matches!(p.definition, PmiDefinition::GeometricTolerance { .. }))
            .collect::<Vec<_>>();
        assert_eq!(tolerances.len(), if active > 0 { 2 } else { 1 });
        if active > 0 {
            assert_eq!(tolerances[0].targets, tolerances[1].targets);
            let PmiDefinition::GeometricTolerance {
                magnitude,
                datum_system: Some(system),
                composite_of,
                ..
            } = &tolerances[1].definition
            else {
                panic!("secondary tolerance");
            };
            assert_eq!(composite_of.as_ref(), Some(&tolerances[0].id));
            assert!(
                (stated(magnitude.as_ref()).expect("magnitude") - 0.127).abs() < VALUE_TOLERANCE
            );
            let frame = ir
                .model
                .pmi
                .iter()
                .find(|p| &p.id == system)
                .expect("secondary frame");
            let PmiDefinition::DatumSystem { references } = &frame.definition else {
                panic!("secondary datum system");
            };
            assert_eq!(
                references.as_slice().len(),
                usize::try_from(active).expect("small count")
            );
        }
    }
}

#[test]
fn common_compartment_keeps_shared_precedence() {
    let (ir, stats) = decode(&fixture(Options {
        case: FixtureCase::CommonDatums,
        ..Options::default()
    }));
    assert_eq!(stats.main_tolerances, 1);
    let frame = ir
        .model
        .pmi
        .iter()
        .find_map(|p| match &p.definition {
            PmiDefinition::DatumSystem { references } => Some(references),
            _ => None,
        })
        .expect("datum frame");
    assert_eq!(
        frame
            .as_slice()
            .iter()
            .map(|r| r.precedence.get())
            .collect::<Vec<_>>(),
        [1, 2, 2]
    );
}

#[test]
fn unknown_subtype_owner_key_and_duplicate_stay_native() {
    for options in [
        Options {
            subtype: 99,
            ..Options::default()
        },
        Options {
            case: FixtureCase::WrongOwner,
            ..Options::default()
        },
        Options {
            case: FixtureCase::WrongMainKey,
            ..Options::default()
        },
        Options {
            case: FixtureCase::AbsentAspectMainKey,
            ..Options::default()
        },
        Options {
            definition_end: 0x83,
            ..Options::default()
        },
        Options {
            case: FixtureCase::DuplicateField,
            ..Options::default()
        },
    ] {
        let (ir, stats) = decode(&fixture(options));
        assert!(ir.model.pmi.is_empty());
        assert_eq!(stats.annotations, 0);
        assert_eq!(stats.unresolved_candidates, 1);
    }
}

#[test]
fn a_main_key_is_on_the_magnitude_or_on_a_reference_of_its_field() {
    for options in [
        Options {
            definition_end: 0x82,
            ..Options::default()
        },
        Options {
            case: FixtureCase::AspectMainKey,
            ..Options::default()
        },
    ] {
        let (ir, stats) = decode(&fixture(options));
        assert_eq!(stats.main_tolerances, 1);
        assert_eq!(stats.unresolved_candidates, 0);
        assert_eq!(first_magnitude(&ir), Some(0.762));
    }
}

#[test]
fn a_secondary_without_its_upper_segment_has_no_composite_link() {
    let (ir, stats) = decode(&fixture(Options {
        secondary: 1,
        case: FixtureCase::WrongMainKey,
        ..Options::default()
    }));
    assert_eq!(stats.secondary_tolerances, 1);
    assert_eq!(stats.unresolved_composite_links, 1);
    assert!(ir.model.pmi.iter().all(|p| !matches!(
        p.definition,
        PmiDefinition::GeometricTolerance {
            composite_of: Some(_),
            ..
        }
    )));
}

#[test]
fn blob_containing_a_complete_tolerance_field_does_not_create_a_duplicate() {
    let (_, stats) = decode(&fixture(Options {
        case: FixtureCase::InstanceBlobDecoy,
        ..Options::default()
    }));
    assert_eq!(stats.main_tolerances, 1);
}

#[test]
fn source_frame_mismatch_rejects_retained_native_values() {
    let bytes = fixture(Options::default());
    let native = CatiaNative::decode_with_record_ranges(&bytes, &[]);
    let mut mismatch = bytes.clone();
    mismatch[2..6].copy_from_slice(&6_u32.to_le_bytes());
    assert_transfer_withholds_all(&mismatch, &native, &ModelingGraphScope::Unscoped);
}

#[test]
fn characteristic_domain_is_scoped_and_does_not_use_instance_names() {
    use GeometricToleranceKind as Kind;
    let with = "CATTPSToleranceWithDRF";
    let without = "CATTPSToleranceWithoutDRF";
    for (entity, value, expected) in [
        (with, 5, Kind::Perpendicularity),
        (with, 6, Kind::Parallelism),
        (with, 13, Kind::Position),
        (with, 14, Kind::Concentricity),
        (with, 19, Kind::LineProfile),
        (with, 22, Kind::SurfaceProfile),
        (with, 23, Kind::CircularRunout),
        (with, 25, Kind::TotalRunout),
        (with, 27, Kind::Perpendicularity),
        (with, 29, Kind::Position),
        (without, 0, Kind::Straightness),
        (without, 6, Kind::Flatness),
        (without, 9, Kind::Roundness),
        (without, 11, Kind::Cylindricity),
    ] {
        assert_eq!(
            characteristic(entity, value),
            Some(expected),
            "{entity} {value}"
        );
    }
    for (entity, value) in [(with, 10), (with, 16), (without, 14), (without, 15)] {
        assert!(characteristic(entity, value).is_none(), "{entity} {value}");
    }
}

#[test]
fn contradictory_inline_field_count_withholds_the_tolerance() {
    let mut bytes = fixture(Options::default());
    let mut native = CatiaNative::decode_with_record_ranges(&bytes, &[]);
    let object = &mut native.object_graphs[0].records[0];
    object.inline_body.as_mut().expect("inline object")[2] += 1;
    let at = usize::try_from(object.byte_offset).expect("fixture offset") + 8;
    bytes[at] += 1;
    assert_transfer_withholds_all(&bytes, &native, &ModelingGraphScope::Unscoped);
}

#[test]
fn conflicting_existing_dimension_is_preserved_and_cannot_supply_a_datum() {
    use cadmpeg_ir::pmi::{PmiAnnotation, PmiDimension, PmiDimensionKind, PmiQuantity, PmiValue};
    let bytes = fixture(Options::default());
    let native = CatiaNative::decode_with_record_ranges(&bytes, &[]);
    let datum = native
        .entity_records
        .iter()
        .find(|e| e.entity_id == 5)
        .expect("datum source");
    let mut dimension = PmiDimension::new(PmiDimensionKind::Size);
    dimension.nominal = Some(cadmpeg_ir::design::dimension::Dimension::Literal(
        PmiValue::new(35.0, PmiQuantity::Length).expect("finite length"),
    ));
    let mut existing = PmiAnnotation::new(
        super::identifier(datum.byte_offset, "datum", 0).expect("fixture identity"),
        Vec::new(),
        PmiDefinition::Dimension(dimension),
    );
    existing.name = Some("existing dimension".to_owned());
    let mut ir = CadIr::empty();
    ir.model.pmi.push(existing.clone());
    let mut annotations = cadmpeg_ir::AnnotationBuilder::new();
    let stats = crate::test_support::with_service_context(|ctx| {
        transfer(
            ctx,
            View::over_retained(&bytes),
            &mut ir,
            &mut annotations,
            &native,
            &ModelingGraphScope::Unscoped,
        )
        .expect("collision leaves source native")
    });
    assert_eq!(stats.main_tolerances, 1);
    assert_eq!(stats.unresolved_identity_collisions, 1);
    assert_eq!(stats.unresolved_datum_systems, 1);
    assert_eq!(ir.model.pmi[0], existing);
    assert!(matches!(
        ir.model.pmi[1].definition,
        PmiDefinition::GeometricTolerance {
            datum_system: None,
            ..
        }
    ));
}

#[test]
fn retained_pmi_is_idempotent_and_carries_source_provenance() {
    let bytes = fixture(Options::default());
    let native = CatiaNative::decode_with_record_ranges(&bytes, &[]);
    let mut ir = CadIr::empty();
    let mut annotations = cadmpeg_ir::AnnotationBuilder::new();
    crate::test_support::with_service_context(|ctx| {
        let first = transfer(
            ctx,
            View::over_retained(&bytes),
            &mut ir,
            &mut annotations,
            &native,
            &ModelingGraphScope::Unscoped,
        )
        .expect("first transfer");
        assert_eq!(first.main_tolerances, 1);
        let before = ir.clone();
        let second = transfer(
            ctx,
            View::over_retained(&bytes),
            &mut ir,
            &mut annotations,
            &native,
            &ModelingGraphScope::Unscoped,
        )
        .expect("repeated transfer");
        assert_eq!(second.annotations, 0);
        assert_eq!(second.unresolved_identity_collisions, 0);
        assert_eq!(second.unresolved_candidates, 0);
        assert_eq!(ir, before);
    });
    let annotations = annotations.build();
    assert!(ir.model.pmi.iter().all(|p| {
        !annotations.provenance.contains_key(p.id.as_str())
            && annotations.exactness()[p.id.as_str()].entity() == Exactness::Derived
    }));
}

#[test]
fn entity_limit_refuses_before_mutating_the_model() {
    let bytes = fixture(Options::default());
    let native = CatiaNative::decode_with_record_ranges(&bytes, &[]);
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let mut policy = cadmpeg_core::decode::DecodePolicy::service();
    policy.limits.max_entities = 0;
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&bytes, &arena, &policy)
        .expect("bounded source");
    let mut ir = CadIr::empty();
    let mut annotations = cadmpeg_ir::AnnotationBuilder::new();
    let error = transfer(
        &ctx,
        View::over_retained(&bytes),
        &mut ir,
        &mut annotations,
        &native,
        &ModelingGraphScope::Unscoped,
    )
    .err()
    .expect("entity refusal");
    assert!(matches!(error, cadmpeg_core::CodecError::ResourceLimit(_)));
    assert!(ir.model.pmi.is_empty());
}

#[test]
fn a_negative_main_loses_its_magnitude_alone() {
    let (ir, stats) = decode(&fixture(Options {
        case: FixtureCase::NegativeMain,
        secondary: 1,
        subtype: 22,
        ..Options::default()
    }));
    assert_eq!(stats.main_tolerances, 1);
    assert_eq!(stats.secondary_tolerances, 1);
    assert_eq!(stats.unresolved_candidates, 0);
    assert_eq!(stats.unresolved_magnitudes, 1);
    let tolerances = ir
        .model
        .pmi
        .iter()
        .filter_map(|p| match &p.definition {
            PmiDefinition::GeometricTolerance {
                tolerance,
                magnitude,
                ..
            } => Some((tolerance, stated(magnitude.as_ref()))),
            _ => None,
        })
        .collect::<Vec<_>>();
    let [(main, None), (secondary, Some(magnitude))] = tolerances.as_slice() else {
        panic!("a main tolerance with no magnitude and its secondary: {tolerances:?}");
    };
    assert_eq!(**main, GeometricToleranceKind::SurfaceProfile);
    assert_eq!(**secondary, GeometricToleranceKind::SurfaceProfile);
    assert!((magnitude - 0.127).abs() < VALUE_TOLERANCE);
}

#[test]
fn secondary_value_survives_without_a_system_that_would_split_a_common_compartment() {
    let (ir, stats) = decode(&fixture(Options {
        case: FixtureCase::CommonDatums,
        secondary: 2,
        subtype: 22,
        ..Options::default()
    }));
    assert_eq!(stats.main_tolerances, 1);
    assert_eq!(stats.secondary_tolerances, 1);
    assert_eq!(stats.unresolved_datum_systems, 1);
    assert_eq!(
        ir.model
            .pmi
            .iter()
            .filter(|p| matches!(p.definition, PmiDefinition::GeometricTolerance { .. }))
            .count(),
        2
    );
}

#[test]
fn secondary_metadata_key_binds_its_frame_or_reports_unresolved_meaning() {
    for unrelated in [false, true] {
        let stats = decode_one_secondary(if unrelated {
            FixtureCase::UnrelatedSecondaryKey
        } else {
            FixtureCase::SecondaryFrameKey
        });
        assert_eq!(stats.main_tolerances, 1);
        assert_eq!(stats.secondary_tolerances, 1);
        assert_eq!(stats.unresolved_field_keys, usize::from(unrelated));
    }
}

#[test]
fn ambiguous_or_unresolvable_secondary_key_members_keep_the_secondary() {
    for (case, unresolved_keys) in [
        (FixtureCase::AmbiguousSecondaryKey, 1),
        (FixtureCase::UnresolvableSecondaryMember, 1),
    ] {
        let stats = decode_one_secondary(case);
        assert_eq!(stats.main_tolerances, 1);
        assert_eq!(stats.secondary_tolerances, 1);
        assert_eq!(stats.unresolved_field_keys, unresolved_keys);
        assert_eq!(stats.unresolved_secondaries, 0);
    }
}

#[test]
fn missing_or_repeated_secondary_field_charges_an_untransferred_secondary() {
    for case in [
        FixtureCase::MissingSecondaryField,
        FixtureCase::RepeatedSecondaryField,
    ] {
        let stats = decode_one_secondary(case);
        assert_eq!(stats.main_tolerances, 1);
        assert_eq!(stats.secondary_tolerances, 0);
        assert_eq!(stats.unresolved_secondaries, 1);
    }
}

#[test]
fn unreadable_secondary_magnitude_is_lost_alone() {
    let (ir, stats) = decode(&fixture(Options {
        secondary: 1,
        secondary_literal: Some(0x55),
        ..Options::default()
    }));
    assert_eq!(stats.main_tolerances, 1);
    assert_eq!(stats.secondary_tolerances, 1);
    assert_eq!(stats.unresolved_secondaries, 0);
    assert_eq!(stats.unresolved_magnitudes, 1);
    assert_system_without_magnitude(&ir);
}

#[test]
fn admitted_8193_trailer_and_unsupported_trailer_are_distinct() {
    let (_, admitted) = decode(&fixture(Options {
        trailer: 0x93,
        ..Options::default()
    }));
    assert_eq!(admitted.main_tolerances, 1);
    let (ir, unsupported) = decode(&fixture(Options {
        trailer: 0x55,
        secondary: 1,
        ..Options::default()
    }));
    assert_eq!(unsupported.annotations, 0);
    assert!(ir.model.pmi.is_empty());
}

#[test]
fn keyless_main_declaration_transfers_the_tolerance() {
    let (ir, stats) = decode(&fixture(Options {
        case: FixtureCase::KeylessMain,
        ..Options::default()
    }));
    assert_eq!(stats.main_tolerances, 1);
    assert!(ir.model.pmi.iter().any(|p| matches!(
        &p.definition,
        PmiDefinition::GeometricTolerance { magnitude, .. }
            if stated(magnitude.as_ref())
                .is_some_and(|value| (value - 0.762).abs() < VALUE_TOLERANCE)
    )));
}

#[test]
fn unsupported_magnitude_trailer_withholds_the_magnitude_alone() {
    let (ir, stats) = decode(&fixture(Options {
        magnitude_trailer: Some(0x55),
        ..Options::default()
    }));
    assert_eq!(stats.main_tolerances, 1);
    assert_eq!(stats.unresolved_candidates, 0);
    assert_eq!(stats.unresolved_magnitudes, 1);
    assert_system_without_magnitude(&ir);
}

#[test]
fn source_closed_length_tolerances_decode_one_and_zero_control_values() {
    for (literal, expected) in [(0xe7, 1.0), (0xe8, 0.0)] {
        let (ir, stats) = decode(&fixture(Options {
            main_literal: Some(literal),
            ..Options::default()
        }));
        assert_eq!(stats.main_tolerances, 1);
        let magnitude = first_magnitude(&ir).expect("control-valued magnitude");
        assert!((magnitude - expected).abs() < VALUE_TOLERANCE);
    }
}

#[test]
fn control_valued_magnitudes_are_derived_and_binary64_magnitudes_are_byte_exact() {
    for (literal, expected) in [
        (None, Exactness::ByteExact),
        (Some(0xe7), Exactness::Derived),
        (Some(0xe8), Exactness::Derived),
    ] {
        let bytes = fixture(Options {
            main_literal: literal,
            ..Options::default()
        });
        let native = CatiaNative::decode_with_record_ranges(&bytes, &[]);
        let mut ir = CadIr::empty();
        let mut annotations = cadmpeg_ir::AnnotationBuilder::new();
        crate::test_support::with_service_context(|ctx| {
            transfer(
                ctx,
                View::over_retained(&bytes),
                &mut ir,
                &mut annotations,
                &native,
                &ModelingGraphScope::Unscoped,
            )
            .expect("source-bound PMI")
        });
        let tolerance = ir
            .model
            .pmi
            .iter()
            .find(|p| matches!(p.definition, PmiDefinition::GeometricTolerance { .. }))
            .expect("geometric tolerance");
        let annotations = annotations.build();
        let note = annotations
            .exactness()
            .get(tolerance.id.as_str())
            .expect("tolerance exactness");
        assert_eq!(
            note.fields().get("definition.magnitude").copied(),
            Some(expected)
        );
    }
}

#[test]
fn malformed_secondary_metadata_key_does_not_become_an_unresolved_key() {
    let stats = decode_one_secondary(FixtureCase::MalformedSecondaryKey);
    assert_eq!(stats.main_tolerances, 1);
    assert_eq!(stats.secondary_tolerances, 0);
    assert_eq!(stats.unresolved_field_keys, 0);
}

fn declaration_fixture_with_decoy(
    prefix: &[u8],
    fake_tail: &[u8],
) -> (
    crate::native::entity_record::CatiaEntityRecord,
    super::Field<'static>,
) {
    let bytes = fixture(Options::default());
    let native = CatiaNative::decode_with_record_ranges(&bytes, &[]);
    let mut entity = native
        .entity_records
        .iter()
        .find(|e| e.entity_id == 1)
        .expect("tolerance source")
        .clone();
    let names = ["TolBloc", "CATTPSToleranceData"];
    let mut raw = prefix.to_vec();
    raw.extend(scalar_declaration(
        names,
        &[99, 0, 0, 0, 0],
        Some(key(2)),
        Options::default(),
    ));
    raw.extend(fake_tail);
    raw.extend(scalar_declaration(
        names,
        &[6, 0, 0, 1, 9],
        Some(key(2)),
        Options::default(),
    ));
    raw.extend(field_pair(
        ["TolWiDRF", "CATTPSToleranceWiDRFData"],
        Options::default(),
    ));
    entity.body = crate::native::entity_record::CatiaEntityRecordBody::Inline(inline_entity(
        entity.entity_id,
        ["tolerance", "CATTPSToleranceWithDRF"],
        raw,
        Options::default(),
    ));
    let mut schemas = [[0; 2]; super::MAX_INLINE_VALUES];
    let selected_pair = field_pair(names, Options::default());
    let mut selected = View::over_retained(&selected_pair);
    let schema = [
        super::read_catalog_entry(&mut selected).expect("field schema"),
        super::read_catalog_entry(&mut selected).expect("field storage"),
    ];
    let next_pair = field_pair(["TolWiDRF", "CATTPSToleranceWiDRFData"], Options::default());
    let mut next = View::over_retained(&next_pair);
    schemas[0] = schema;
    schemas[1] = [
        super::read_catalog_entry(&mut next).expect("next schema"),
        super::read_catalog_entry(&mut next).expect("next storage"),
    ];
    let empty = super::Group {
        view: View::over_retained(&[]),
        count: 0,
    };
    (
        entity,
        super::Field {
            schema,
            schemas,
            schema_count: 2,
            schema_position: 0,
            references: empty,
            parameters: empty,
        },
    )
}

#[test]
fn complete_inline_items_hide_declaration_prefix_bytes() {
    let next = field_pair(["TolWiDRF", "CATTPSToleranceWiDRFData"], Options::default());
    let (entity, field) = declaration_fixture_with_decoy(&[0x8e, 0xef, 0x84], &next);
    assert_eq!(
        super::scalar_declaration(&entity, &field)
            .expect("real declaration after inline packet")
            .values[0],
        6
    );
}

#[test]
fn inline_identity_payload_does_not_start_a_declaration_token() {
    for code in [0xe5_u32, 0xe6, 0x80, 0x32] {
        let (_, stats) = decode(&fixture(Options {
            base: code - 4,
            ..Options::default()
        }));
        assert_eq!(stats.main_tolerances, 1);
    }
}

#[test]
fn tabulated_display_preserves_the_independent_numeric_magnitude() {
    let (ir, stats) = decode(&fixture(Options {
        main_value: 0.127,
        case: FixtureCase::Tabulated,
        ..Options::default()
    }));
    assert_eq!(stats.main_tolerances, 1);
    assert_eq!(stats.unresolved_semantics, 1);
    let magnitude = first_magnitude(&ir).expect("typed numeric magnitude");
    assert!((magnitude - 0.127).abs() < VALUE_TOLERANCE);
}

#[test]
fn unresolved_scope_and_another_graph_cannot_supply_pmi() {
    let bytes = fixture(Options::default());
    let native = CatiaNative::decode_with_record_ranges(&bytes, &[]);
    for scope in [
        ModelingGraphScope::Unresolved,
        ModelingGraphScope::Scoped("another graph".to_owned()),
    ] {
        assert_transfer_withholds_all(&bytes, &native, &scope);
    }
}

#[test]
fn another_model_arena_reports_a_generated_tolerance_id_collision() {
    let bytes = fixture(Options::default());
    let native = CatiaNative::decode_with_record_ranges(&bytes, &[]);
    let datum = native
        .entity_records
        .iter()
        .find(|e| e.entity_id == 1)
        .expect("tolerance source");
    let id =
        super::identifier(datum.byte_offset, "geometric-tolerance", 0).expect("tolerance identity");
    let mut ir = CadIr::empty();
    ir.geometry.points.push(cadmpeg_ir::topology::Point::new(
        cadmpeg_ir::ids::PointId::mint(id.as_str().to_owned()).expect("fixture identity"),
        cadmpeg_ir::units::FinitePoint3::new(cadmpeg_ir::math::Point3::new(1.0, 2.0, 3.0))
            .expect("finite point"),
        None,
    ));
    let before = ir.clone();
    let mut annotations = cadmpeg_ir::AnnotationBuilder::new();
    let stats = crate::test_support::with_service_context(|ctx| {
        transfer(
            ctx,
            View::over_retained(&bytes),
            &mut ir,
            &mut annotations,
            &native,
            &ModelingGraphScope::Unscoped,
        )
        .expect("cross-arena collision")
    });
    assert_eq!(stats.annotations, 0);
    assert_eq!(stats.unresolved_identity_collisions, 1);
    assert_eq!(stats.unresolved_candidates, 1);
    assert_eq!(ir, before);
}

#[test]
fn provenance_retention_refusal_keeps_model_and_annotation_tables_unchanged() {
    use cadmpeg_ir::pmi::DatumReference;
    let bytes = fixture(Options::default());
    let native = CatiaNative::decode_with_record_ranges(&bytes, &[]);
    let (admitted, _) = decode(&bytes);
    let mut model_bytes = 0;
    for pmi in &admitted.model.pmi {
        model_bytes +=
            std::mem::size_of::<cadmpeg_ir::pmi::PmiAnnotation>() + pmi.id.as_str().len();
        for target in &pmi.targets {
            model_bytes += std::mem::size_of::<cadmpeg_ir::references::InstanceTarget<PmiTarget>>();
            if let Some(source_id) = target.entity.unresolved_text() {
                model_bytes += source_id.len();
            }
        }
        match &pmi.definition {
            PmiDefinition::Datum { identification } => {
                model_bytes += identification
                    .as_ref()
                    .map_or(0, |value| value.as_str().len());
            }
            PmiDefinition::DatumSystem { references } => {
                for reference in references.as_slice() {
                    model_bytes +=
                        std::mem::size_of::<DatumReference>() + reference.datum.as_str().len();
                }
            }
            PmiDefinition::GeometricTolerance {
                datum_system: Some(system),
                ..
            } => model_bytes += system.as_str().len(),
            _ => {}
        }
    }
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let mut policy = cadmpeg_core::decode::DecodePolicy::service();
    policy.limits.max_retained_bytes = u64::try_from(model_bytes).expect("bounded model size");
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&bytes, &arena, &policy)
        .expect("bounded source");
    let mut ir = CadIr::empty();
    let before = ir.clone();
    let mut annotations = cadmpeg_ir::AnnotationBuilder::new();
    let error = transfer(
        &ctx,
        View::over_retained(&bytes),
        &mut ir,
        &mut annotations,
        &native,
        &ModelingGraphScope::Unscoped,
    )
    .err()
    .expect("provenance needs additional retained bytes");
    assert!(matches!(error, cadmpeg_core::CodecError::ResourceLimit(_)));
    assert_eq!(ir, before);
    assert_eq!(annotations.build(), cadmpeg_ir::Annotations::default());
}

#[test]
fn actual_output_budget_admits_incremental_staging_and_reuse_at_zero_remaining_budget() {
    // Each of the two transfers reads the shape aspect of the two tolerances,
    // of three datums, and again of the datum of the secondary.
    const ASPECTS_READ: usize = 2 * 6;
    let bytes = fixture(Options {
        secondary: 1,
        ..Options::default()
    });
    let native = CatiaNative::decode_with_record_ranges(&bytes, &[]);
    let (expected, expected_stats) = decode(&bytes);
    let retained = expected
        .model
        .pmi
        .iter()
        .map(|p| super::retained_size(p).expect("output size"))
        .sum::<usize>();
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let mut policy = cadmpeg_core::decode::DecodePolicy::service();
    policy.limits.max_entities =
        u64::try_from(expected.model.pmi.len() + ASPECTS_READ).expect("output count");
    policy.limits.max_retained_bytes = u64::try_from(retained).expect("output bytes");
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&bytes, &arena, &policy)
        .expect("bounded source");
    let mut ir = CadIr::empty();
    let mut annotations = cadmpeg_ir::AnnotationBuilder::new();
    let first = transfer(
        &ctx,
        View::over_retained(&bytes),
        &mut ir,
        &mut annotations,
        &native,
        &ModelingGraphScope::Unscoped,
    )
    .expect("actual output budget");
    assert_eq!(first.annotations, expected_stats.annotations);
    assert_eq!(ir, expected);
    let before = annotations.build();
    let mut annotations = cadmpeg_ir::AnnotationBuilder::resume(before.clone());
    let second = transfer(
        &ctx,
        View::over_retained(&bytes),
        &mut ir,
        &mut annotations,
        &native,
        &ModelingGraphScope::Unscoped,
    )
    .expect("identical records consume no retained budget");
    assert_eq!(second.annotations, 0);
    assert_eq!(second.unresolved_candidates, 0);
    assert_eq!(ir, expected);
    assert_eq!(annotations.build(), before);
}

#[test]
fn closed_target_members_and_tolerance_values_survive_partial_or_multiple_rosters() {
    for (case, target_count, unresolved_roster) in [
        (FixtureCase::NullTarget, 0, 1),
        (FixtureCase::AmbiguousTargets, 1, 1),
        (FixtureCase::MultipleTargets, 2, 0),
    ] {
        let (ir, stats) = decode(&fixture(Options {
            case,
            ..Options::default()
        }));
        assert_eq!(stats.main_tolerances, 1);
        assert_eq!(stats.unresolved_candidates, 0);
        assert_eq!(stats.unresolved_target_bindings, unresolved_roster);
        assert_eq!(stats.unresolved_bindings, 3 + target_count);
        assert_eq!(stats.unresolved_datum_systems, 0);
        let annotation = ir
            .model
            .pmi
            .iter()
            .find(|p| matches!(p.definition, PmiDefinition::GeometricTolerance { .. }))
            .expect("source quantity");
        assert_eq!(annotation.targets.len(), target_count);
        if target_count == 2 {
            assert_ne!(annotation.targets[0], annotation.targets[1]);
        }
        let PmiDefinition::GeometricTolerance {
            magnitude,
            datum_system,
            ..
        } = &annotation.definition
        else {
            panic!("tolerance")
        };
        assert!((stated(magnitude.as_ref()).expect("magnitude") - 0.762).abs() < VALUE_TOLERANCE);
        assert!(datum_system.is_some());
    }
}

#[test]
fn an_unsupported_later_datum_keeps_the_main_value_and_independently_closed_secondary_prefix() {
    let (ir, stats) = decode(&fixture(Options {
        case: FixtureCase::UnsupportedLastDatum,
        secondary: 1,
        ..Options::default()
    }));
    assert_eq!(stats.main_tolerances, 1);
    assert_eq!(stats.secondary_tolerances, 1);
    assert_eq!(stats.unresolved_datum_systems, 1);
    assert_eq!(stats.unresolved_candidates, 0);
    let tolerances = ir
        .model
        .pmi
        .iter()
        .filter_map(|p| match &p.definition {
            PmiDefinition::GeometricTolerance {
                magnitude,
                datum_system,
                ..
            } => {
                assert_eq!(
                    p.unstated,
                    datum_system.is_none().then_some(Unstated::Members)
                );
                Some((stated(magnitude.as_ref()).expect("magnitude"), datum_system))
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(tolerances.len(), 2);
    assert!(tolerances
        .iter()
        .any(|(v, s)| (*v - 0.762).abs() < VALUE_TOLERANCE && s.is_none()));
    let secondary = tolerances
        .iter()
        .find(|(v, _)| (*v - 0.127).abs() < VALUE_TOLERANCE)
        .expect("secondary value");
    let system = ir
        .model
        .pmi
        .iter()
        .find(|p| Some(&p.id) == secondary.1.as_ref())
        .expect("source prefix");
    let PmiDefinition::DatumSystem { references } = &system.definition else {
        panic!("datum system")
    };
    assert_eq!(references.as_slice().len(), 1);
}

#[test]
fn an_unknown_datum_transition_keeps_the_quantity_without_shortening_the_system() {
    let (ir, stats) = decode(&fixture(Options {
        case: FixtureCase::MalformedTransition,
        ..Options::default()
    }));
    assert_eq!(stats.main_tolerances, 1);
    assert_eq!(stats.unresolved_datum_systems, 1);
    assert!(matches!(
        ir.model.pmi.as_slice(),
        [cadmpeg_ir::pmi::PmiAnnotation {
            definition: PmiDefinition::GeometricTolerance {
                datum_system: None,
                ..
            },
            ..
        }]
    ));
}

const FRAME: u8 = 40;
const MAXIMUM: u32 = 9 << 24;

fn displayed(rows: &[u8], cells: &[&'static str]) -> NamedEntity {
    NamedEntity::new(FRAME, "DftGDT")
        .property("BoxNumber", Property::Integers(rows.to_vec()))
        .property("StringList", Property::Texts(cells.to_vec()))
}

fn tolerances(ir: &CadIr) -> Vec<&PmiDefinition> {
    let definitions = ir.model.pmi.iter().map(|p| &p.definition);
    definitions
        .filter(|it| matches!(it, PmiDefinition::GeometricTolerance { .. }))
        .collect()
}

#[test]
fn a_displayed_frame_states_the_modifiers_of_its_tolerance_and_its_datums() {
    let drawing = named_stream(&[displayed(
        &[4],
        &[
            r"{{\ql\f1 \symb <DIAMETER>}{\ql\f1 .030}{\ql\f1 \symb <MAXMATERIAL>}}",
            r"{{\ql\f1 A}}",
            r"{{\ql\f1 B}{\ql\f1 \symb <MAXMATERIAL>}}",
            r"{{\ql\f1 C}}",
        ],
    )
    .property("LowerText", Property::Text(r"{{\ql\f1 2 SURFACES}}"))]);
    for (material, read) in [(MAXIMUM, true), (0, false)] {
        let bytes = fixture(Options {
            wide: true,
            subtype: 13,
            material,
            link: Some(FRAME.into()),
            ..Options::default()
        });
        let (ir, stats) = decode_with(&bytes, &SelectedTargets::default(), &drawing);
        assert_eq!(stats.main_tolerances, 1);
        assert_eq!(stats.unresolved_semantics, usize::from(!read));
        let [PmiDefinition::GeometricTolerance {
            modifiers,
            zones,
            datum_system: Some(system),
            ..
        }] = tolerances(&ir)[..]
        else {
            panic!("one tolerance with datums");
        };
        let forms = zones.iter().map(|zone| &zone.form).collect::<Vec<_>>();
        let system = ir.model.pmi.iter().find(|p| p.id == *system);
        let PmiDefinition::DatumSystem { references } = &system.expect("system").definition else {
            panic!("datum system");
        };
        let datums = references.as_slice().iter();
        let datums = datums.map(|it| it.modifiers.as_slice()).collect::<Vec<_>>();
        if read {
            assert_eq!(*modifiers, [ToleranceModifier::MaximumMaterialRequirement]);
            assert_eq!(forms, [&ToleranceZoneForm::CylindricalOrCircular]);
            assert_eq!(
                datums,
                [&[][..], &[DatumModifier::MaximumMaterialRequirement], &[]]
            );
        } else {
            assert!(modifiers.is_empty() && forms.is_empty());
            assert!(datums.iter().all(|modifiers| modifiers.is_empty()));
        }
        let tolerance = ir
            .model
            .pmi
            .iter()
            .find(|p| matches!(p.definition, PmiDefinition::GeometricTolerance { .. }))
            .expect("tolerance");
        let note = ir.model.pmi.iter().find_map(|p| match &p.definition {
            PmiDefinition::Presentation(note) => Some(note),
            _ => None,
        });
        let note = note.expect("the text below the frame");
        assert_eq!(note.form, Some(PresentationForm::Note));
        assert_eq!(note.text.as_deref(), Some("2 SURFACES"));
        assert_eq!(note.semantics, std::slice::from_ref(&tolerance.id));
    }
}

#[test]
fn a_displayed_unit_and_displacement_have_the_stored_lengths() {
    let displaying = |cell: &'static str| {
        named_stream(&[displayed(
            &[4],
            &[cell, r"{{\ql\f1 A}}", r"{{\ql\f1 B}}", r"{{\ql\f1 C}}"],
        )])
    };
    let definition = |options: Options, cell| {
        let options = Options {
            subtype: 22,
            link: Some(FRAME.into()),
            ..options
        };
        let drawing = displaying(cell);
        let (ir, stats) = decode_with(&fixture(options), &SelectedTargets::default(), &drawing);
        assert_eq!(stats.main_tolerances, 1);
        let [PmiDefinition::GeometricTolerance {
            defined_unit,
            defined_area_unit,
            defined_area_second_unit,
            displacement,
            ..
        }] = tolerances(&ir)[..]
        else {
            panic!("one tolerance");
        };
        let size = defined_unit.map(|size| size.value.get());
        let second = defined_area_second_unit.map(|size| size.value.get());
        let displacement = displacement.map(cadmpeg_ir::scalar::Length::get);
        (
            (size, defined_area_unit.clone(), second, displacement),
            stats.unresolved_semantics,
        )
    };
    let unit = |shape, cell| {
        let options = Options {
            unit_basis: Some(shape),
            ..Options::default()
        };
        definition(options, cell)
    };
    let line = r"{{\ql\f1 .030/.250}}";
    let circle = r"{{\ql\f1 .030/}{\ql\f1 \symb <DIAMETER>}{\ql\f1 .250}}";
    let rectangle = r"{{\ql\f1 .030/.250X.500}}";
    let unread = ((None, None, None, None), 1);
    assert_eq!(unit(2, line), ((Some(6.35), None, None, None), 0));
    let area = Some(DefinedAreaUnit::Circular);
    assert_eq!(unit(1, circle), ((Some(6.35), area, None, None), 0));
    let area = Some(DefinedAreaUnit::Rectangular);
    assert_eq!(
        unit(3, rectangle),
        ((Some(6.35), area, Some(12.7), None), 0)
    );
    assert_eq!(unit(1, line), unread);
    assert_eq!(unit(4, line), unread);
    let displaced = Options {
        displacement: Some(0.254),
        ..Options::default()
    };
    let cell = r"{{\ql\f1 .030}{\ql\f1 \symb <Unequally>}{\ql\f1 .010}}";
    assert_eq!(
        definition(displaced, cell),
        ((None, None, None, Some(0.254)), 0)
    );
    assert_eq!(definition(Options::default(), cell), unread);
}

#[test]
fn a_composite_frame_displays_one_row_for_each_segment() {
    let cells = [
        r"{{\ql\f1 .762}{\ql\f1 \symb <ST>}}",
        r"{{\ql\f1 A}}",
        r"{{\ql\f1 B}}",
        r"{{\ql\f1 C}}",
        r"{{\ql\f1 .127}}",
        r"{{\ql\f1 A}}",
    ];
    for (rows, unresolved) in [(&[4, 2][..], 0), (&[4, 1], 2), (&[6], 2), (&[4, 3], 2)] {
        let bytes = fixture(Options {
            subtype: 22,
            secondary: 1,
            link: Some(FRAME.into()),
            ..Options::default()
        });
        let drawing = named_stream(&[displayed(rows, &cells)]);
        let (ir, stats) = decode_with(&bytes, &SelectedTargets::default(), &drawing);
        assert_eq!(stats.secondary_tolerances, 1);
        assert_eq!(stats.unresolved_semantics, unresolved, "{rows:?}");
        let modifiers = tolerances(&ir).into_iter().map(|it| match it {
            PmiDefinition::GeometricTolerance { modifiers, .. } => modifiers.as_slice(),
            _ => &[],
        });
        let main: &[_] = if unresolved == 0 {
            &[ToleranceModifier::StatisticalTolerance]
        } else {
            &[]
        };
        assert_eq!(modifiers.collect::<Vec<_>>(), [main, &[]]);
    }
}

/// A record of the source graph and the entities and parameters of its fields.
type Grouped = (
    u32,
    &'static str,
    Vec<([&'static str; 2], Vec<u32>, Vec<u32>)>,
);

const GROUP: [&str; 2] = ["Components", "RGESpecObject"];
const SELECTION: [&str; 2] = ["AgregatedGeom", "RGEComponent"];

fn group(id: u32, members: &[u32]) -> Grouped {
    (id, "CATMmrTTRS", vec![(GROUP, members.to_vec(), vec![])])
}

fn component(id: u32, selection: u32) -> Grouped {
    (id, "CATMmrRGE", vec![(SELECTION, vec![], vec![selection])])
}

/// The targets of the tolerance, where `grouped` states its shape aspect as
/// record 11 and the members of the aspect.
fn aspect_targets(
    grouped: &[Grouped],
    targets: impl FnOnce(u64) -> SelectedTargets,
) -> (Vec<PmiTarget>, Transfer) {
    let options = Options::default();
    let mut records = source_records(options);
    for (id, class, fields) in grouped {
        let some = |ids: &[u32]| ids.iter().copied().map(Some).collect::<Vec<_>>();
        let body = fields.iter().flat_map(|(names, references, parameters)| {
            instance_field(*names, &some(references), &some(parameters), options)
        });
        let count = u8::try_from(fields.len()).expect("few fields");
        let schema = if *class == "CATMmrTTRS" {
            "aspect"
        } else {
            "component"
        };
        // Shape aspects have no owner.
        let mut object = vec![0, 0x81 + count];
        object.extend(body);
        let record = (
            inline_entity(*id, [schema, class], Vec::new(), options),
            object,
        );
        match records.get_mut(usize::try_from(*id).expect("small id") - 1) {
            Some(stored) => *stored = record,
            None => records.push(record),
        }
    }
    let bytes = stream(records);
    let native = CatiaNative::decode_with_record_ranges(&bytes, &[]);
    let targets = targets(native.object_graphs[0].byte_offset);
    let (ir, stats) = decode_with(&bytes, &targets, &[]);
    let tolerance = ir
        .model
        .pmi
        .iter()
        .find(|p| matches!(p.definition, PmiDefinition::GeometricTolerance { .. }));
    let targets = tolerance.expect("a tolerance").targets.iter();
    (targets.map(|it| it.entity.clone()).collect(), stats)
}

fn face(name: &str) -> PmiTarget {
    PmiTarget::Face {
        face: cadmpeg_ir::ids::FaceId::mint(format!("test:model:face#{name}")).expect("an id"),
    }
}

fn selected(graph: u64, faces: &[(u32, &[&str])]) -> SelectedTargets {
    let key = |id| crate::native::display::record_key(graph, id);
    faces
        .iter()
        .map(|(id, names)| (key(*id), names.iter().map(|name| face(name)).collect()))
        .collect()
}

#[test]
fn a_shape_aspect_targets_the_geometry_of_its_groups_once() {
    let grouped = [
        group(11, &[14, 15, 16]),
        component(14, 90),
        group(15, &[17, 14]),
        component(16, 92),
        component(17, 91),
    ];
    let (targets, stats) = aspect_targets(&grouped, |graph| {
        selected(graph, &[(90, &["a"]), (91, &["b", "a"]), (92, &["c"])])
    });
    assert_eq!(targets, ["a", "b", "c"].map(face));
    assert_eq!(stats.unresolved_bindings, 0);
    assert_eq!(stats.unresolved_target_bindings, 0);
}

#[test]
fn a_component_without_current_geometry_keeps_its_own_identity() {
    for other in [
        component(15, 91),
        // A constructed element has no selection.
        (15, "CATMmrRGE", vec![(SELECTION, vec![], vec![])]),
    ] {
        let grouped = [group(11, &[14, 15]), component(14, 90), other];
        let (targets, stats) = aspect_targets(&grouped, |graph| selected(graph, &[(90, &["a"])]));
        let [resolved, unresolved] = targets.as_slice() else {
            panic!("two targets: {targets:?}");
        };
        assert_eq!(*resolved, face("a"));
        assert!(unresolved
            .unresolved_text()
            .is_some_and(|id| id.starts_with("catia:")));
        // The three datums and the tolerance share the aspect.
        assert_eq!(stats.unresolved_bindings, 4);
    }
}

#[test]
fn a_shape_aspect_that_contains_itself_ends() {
    let grouped = [group(11, &[14, 15]), group(14, &[11]), component(15, 90)];
    let (targets, _) = aspect_targets(&grouped, |graph| selected(graph, &[(90, &["a"])]));
    assert_eq!(targets, [face("a")]);
}
