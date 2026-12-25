// SPDX-License-Identifier: Apache-2.0
//! Owned-entity fixture assembler for crate tests.

use crate::test_support::test_cards::{
    card, directory_card, fixed_ascii_with_global, global_card_count, parameter_cards,
    parameter_fragment_count, raw_parameter_cards, raw_parameter_fragment_count,
};

pub(crate) struct OwnedTestEntity {
    pub(crate) entity_type: i64,
    pub(crate) form: i64,
    pub(crate) label: String,
    pub(crate) status: &'static str,
    pub(crate) parameters: String,
}

impl OwnedTestEntity {
    /// An entity from its type, form, label, status number and parameter record.
    pub(crate) fn new(
        entity_type: i64,
        form: i64,
        label: impl Into<String>,
        status: &'static str,
        parameters: impl AsRef<[u8]>,
    ) -> Self {
        Self {
            entity_type,
            form,
            label: label.into(),
            status,
            parameters: String::from_utf8(parameters.as_ref().to_vec())
                .expect("fixture Parameter Data is UTF-8"),
        }
    }
}

/// The Global record of most fixtures: millimetres, IGES 5.3 and 32-bit integers.
pub(crate) const FIXTURE_GLOBAL: &[u8] = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,15H20260714.000000,0.001,1000.0,6Hauthor,3Horg,11,0,0H,0H;";

/// [`FIXTURE_GLOBAL`] with 64-bit integers, the record of [`owned_test_file`].
const INT64_GLOBAL: &[u8] = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,64,38,6,308,15,0H,1.0,2,2HMM,1,1.0,15H20260714.000000,0.001,1000.0,6Hauthor,3Horg,11,0,0H,0H;";

/// Directory fields that are not zero, as (Directory sequence, value).
#[derive(Clone, Copy, Default)]
pub(crate) struct DirectoryFields<'a> {
    pub(crate) colors: &'a [(u32, i64)],
    pub(crate) line_fonts: &'a [(u32, i64)],
    pub(crate) levels: &'a [(u32, i64)],
    pub(crate) line_weights: &'a [(u32, i64)],
    pub(crate) structures: &'a [(u32, i64)],
    pub(crate) transforms: &'a [(u32, i64)],
    pub(crate) label_displays: &'a [(u32, i64)],
}

pub(crate) fn owned_test_file(entities: &[OwnedTestEntity]) -> Vec<u8> {
    owned_test_file_with_colors(entities, &[])
}

fn parse_status(status: &str) -> &'static str {
    match status {
        "00000000" => "00000000",
        "00000100" => "00000100",
        "00000200" => "00000200",
        "00000300" => "00000300",
        "00000400" => "00000400",
        "00000600" => "00000600",
        "00010000" => "00010000",
        "00010001" => "00010001",
        "00010100" => "00010100",
        "00010200" => "00010200",
        "00010500" => "00010500",
        "00020100" => "00020100",
        "00030000" => "00030000",
        other => panic!("unknown fixture status code {other}"),
    }
}

/// Parses one entity per non-empty line: `LABEL[/FORM][@STATUS] PARAMS`.
/// The entity type comes from the leading integer of `PARAMS` (before `,` or `;`).
/// Omitted form defaults to `0`; omitted status defaults to `"00000000"`.
pub(crate) fn parse_owned_entities(spec: &str) -> Vec<OwnedTestEntity> {
    spec.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(|line| {
            let (head, params) = line
                .split_once(char::is_whitespace)
                .unwrap_or_else(|| panic!("fixture line missing parameters: {line}"));
            let params = params.trim();
            let (label_form, status) = match head.split_once('@') {
                Some((lf, s)) => (lf, parse_status(s)),
                None => (head, "00000000"),
            };
            let (label, form) = match label_form.split_once('/') {
                Some((l, f)) => (l, f.parse::<i64>().expect("fixture form")),
                None => (label_form, 0),
            };
            let type_text = params
                .split([',', ';'])
                .next()
                .expect("fixture entity type");
            let entity_type = type_text.parse::<i64>().expect("fixture entity type");
            OwnedTestEntity::new(entity_type, form, label, status, params)
        })
        .collect()
}

pub(crate) fn owned_spec(spec: &str) -> Vec<u8> {
    owned_test_file(&parse_owned_entities(spec))
}

pub(crate) fn owned_spec_with_global(spec: &str, global: &[u8]) -> Vec<u8> {
    owned_test_file_with_global(&parse_owned_entities(spec), global)
}

pub(crate) fn owned_spec_with_fields(
    spec: &str,
    global: &[u8],
    fields: DirectoryFields<'_>,
) -> Vec<u8> {
    owned_test_file_with_fields(&parse_owned_entities(spec), global, fields)
}

pub(crate) fn owned_spec_with_structures(spec: &str, structures: &[(u32, i64)]) -> Vec<u8> {
    owned_test_file_with_structures(&parse_owned_entities(spec), structures)
}

pub(crate) fn owned_spec_with_global_and_line_fonts(
    spec: &str,
    global: &[u8],
    line_fonts: &[(u32, i64)],
) -> Vec<u8> {
    owned_test_file_with_global_and_line_fonts(&parse_owned_entities(spec), global, line_fonts)
}

pub(crate) fn owned_test_file_with_raw_parameters(entities: &[OwnedTestEntity]) -> Vec<u8> {
    owned_test_file_with_parameter_layout(entities, INT64_GLOBAL, &DirectoryFields::default(), true)
}

pub(crate) fn owned_test_file_with_colors(
    entities: &[OwnedTestEntity],
    colors: &[(u32, i64)],
) -> Vec<u8> {
    owned_test_file_with_display(entities, colors, &[])
}

pub(super) fn owned_test_file_with_display(
    entities: &[OwnedTestEntity],
    colors: &[(u32, i64)],
    line_fonts: &[(u32, i64)],
) -> Vec<u8> {
    owned_test_file_with_attributes(entities, colors, line_fonts, &[], &[])
}

pub(super) fn owned_test_file_with_levels(
    entities: &[OwnedTestEntity],
    levels: &[(u32, i64)],
) -> Vec<u8> {
    owned_test_file_with_attributes(entities, &[], &[], levels, &[])
}

pub(super) fn owned_test_file_with_line_weights(
    entities: &[OwnedTestEntity],
    line_weights: &[(u32, i64)],
) -> Vec<u8> {
    owned_test_file_with_attributes(entities, &[], &[], &[], line_weights)
}

fn owned_test_file_with_attributes(
    entities: &[OwnedTestEntity],
    colors: &[(u32, i64)],
    line_fonts: &[(u32, i64)],
    levels: &[(u32, i64)],
    line_weights: &[(u32, i64)],
) -> Vec<u8> {
    owned_test_file_with_directory_fields(entities, colors, line_fonts, levels, line_weights, &[])
}

pub(crate) fn owned_test_file_with_structures(
    entities: &[OwnedTestEntity],
    structures: &[(u32, i64)],
) -> Vec<u8> {
    owned_test_file_with_directory_fields(entities, &[], &[], &[], &[], structures)
}

pub(crate) fn owned_test_file_with_directory_fields(
    entities: &[OwnedTestEntity],
    colors: &[(u32, i64)],
    line_fonts: &[(u32, i64)],
    levels: &[(u32, i64)],
    line_weights: &[(u32, i64)],
    structures: &[(u32, i64)],
) -> Vec<u8> {
    owned_test_file_with_global_and_directory_fields(
        entities,
        INT64_GLOBAL,
        colors,
        line_fonts,
        levels,
        line_weights,
        structures,
    )
}

/// A file of one entity whose Directory Entry states a color, a line font, a
/// level, a line weight and a structure.
pub(crate) fn owned_test_file_with_every_display_field(entity: OwnedTestEntity) -> Vec<u8> {
    owned_test_file_with_directory_fields(
        &[entity],
        &[(1, 9)],
        &[(1, 7)],
        &[(1, 4)],
        &[(1, 3)],
        &[(1, 8)],
    )
}

pub(crate) fn owned_test_file_with_global_and_directory_fields(
    entities: &[OwnedTestEntity],
    global: &[u8],
    colors: &[(u32, i64)],
    line_fonts: &[(u32, i64)],
    levels: &[(u32, i64)],
    line_weights: &[(u32, i64)],
    structures: &[(u32, i64)],
) -> Vec<u8> {
    owned_test_file_with_parameter_layout(
        entities,
        global,
        &DirectoryFields {
            colors,
            line_fonts,
            levels,
            line_weights,
            structures,
            ..DirectoryFields::default()
        },
        false,
    )
}

pub(crate) fn owned_test_file_with_fields(
    entities: &[OwnedTestEntity],
    global: &[u8],
    fields: DirectoryFields<'_>,
) -> Vec<u8> {
    owned_test_file_with_parameter_layout(entities, global, &fields, false)
}

pub(crate) fn owned_test_file_with_global(entities: &[OwnedTestEntity], global: &[u8]) -> Vec<u8> {
    owned_test_file_with_parameter_layout(entities, global, &DirectoryFields::default(), false)
}

pub(crate) fn owned_test_file_with_global_and_line_fonts(
    entities: &[OwnedTestEntity],
    global: &[u8],
    line_fonts: &[(u32, i64)],
) -> Vec<u8> {
    owned_test_file_with_parameter_layout(
        entities,
        global,
        &DirectoryFields {
            line_fonts,
            ..DirectoryFields::default()
        },
        false,
    )
}

pub(crate) fn owned_test_file_with_global_and_line_weights(
    entities: &[OwnedTestEntity],
    global: &[u8],
    line_weights: &[(u32, i64)],
) -> Vec<u8> {
    owned_test_file_with_parameter_layout(
        entities,
        global,
        &DirectoryFields {
            line_weights,
            ..DirectoryFields::default()
        },
        false,
    )
}

fn directory_value(values: &[(u32, i64)], sequence: u32) -> String {
    values
        .iter()
        .find_map(|(entry, value)| (*entry == sequence).then_some(*value))
        .unwrap_or(0)
        .to_string()
}

fn owned_test_file_with_parameter_layout(
    entities: &[OwnedTestEntity],
    global: &[u8],
    fields: &DirectoryFields<'_>,
    raw_parameters: bool,
) -> Vec<u8> {
    let mut bytes = fixed_ascii_with_global(global);
    bytes.truncate(bytes.len() - 81);
    let mut parameter_sequence = 1_u32;
    for (index, entity) in entities.iter().enumerate() {
        let sequence = u32::try_from(index * 2 + 1).unwrap();
        let line_count = if raw_parameters {
            raw_parameter_fragment_count(entity.parameters.as_bytes())
        } else {
            parameter_fragment_count(entity.parameters.as_bytes())
        };
        bytes.extend(directory_card(
            [
                &entity.entity_type.to_string(),
                &parameter_sequence.to_string(),
                &directory_value(fields.structures, sequence),
                &directory_value(fields.line_fonts, sequence),
                &directory_value(fields.levels, sequence),
                "0",
                &directory_value(fields.transforms, sequence),
                &directory_value(fields.label_displays, sequence),
                entity.status,
            ],
            sequence,
        ));
        bytes.extend(directory_card(
            [
                &entity.entity_type.to_string(),
                &directory_value(fields.line_weights, sequence),
                &directory_value(fields.colors, sequence),
                &line_count.to_string(),
                &entity.form.to_string(),
                "",
                "",
                &entity.label,
                "0",
            ],
            sequence + 1,
        ));
        parameter_sequence += u32::try_from(line_count).unwrap();
    }
    parameter_sequence = 1;
    for (index, entity) in entities.iter().enumerate() {
        let sequence = u32::try_from(index * 2 + 1).unwrap();
        let line_count = if raw_parameters {
            raw_parameter_fragment_count(entity.parameters.as_bytes())
        } else {
            parameter_fragment_count(entity.parameters.as_bytes())
        };
        if raw_parameters {
            bytes.extend(raw_parameter_cards(
                entity.parameters.as_bytes(),
                sequence,
                parameter_sequence,
            ));
        } else {
            bytes.extend(parameter_cards(
                entity.parameters.as_bytes(),
                sequence,
                parameter_sequence,
            ));
        }
        parameter_sequence += u32::try_from(line_count).unwrap();
    }
    let global_cards = global_card_count(global);
    bytes.extend(card(
        format!(
            "S0000001G{global_cards:07}D{:07}P{:07}",
            entities.len() * 2,
            parameter_sequence - 1
        )
        .as_bytes(),
        b'T',
        1,
    ));
    bytes
}

pub(crate) fn append_tetrahedral_shell(
    entities: &mut Vec<OwnedTestEntity>,
    label: &str,
    origin: [f64; 3],
    size: f64,
) -> u32 {
    let sequence = |index: usize| u32::try_from(index * 2 + 1).unwrap();
    let first = entities.len();
    let vertices = [
        origin,
        [origin[0] + size, origin[1], origin[2]],
        [origin[0], origin[1] + size, origin[2]],
        [origin[0], origin[1], origin[2] + size],
    ];
    for (index, point) in vertices.iter().enumerate().take(2) {
        entities.push(OwnedTestEntity::new(
            116,
            0,
            format!("{label}P{index}"),
            "00010000",
            format!("116,{},{},{},0;", point[0], point[1], point[2]),
        ));
    }
    for (index, normal) in [
        [0.0, 0.0, -1.0],
        [0.0, -1.0, 0.0],
        [-1.0, 0.0, 0.0],
        [1.0, 1.0, 1.0],
    ]
    .iter()
    .enumerate()
    {
        entities.push(OwnedTestEntity::new(
            123,
            0,
            format!("{label}N{index}"),
            "00010000",
            format!("123,{},{},{};", normal[0], normal[1], normal[2]),
        ));
    }
    for (index, (point_offset, normal_offset)) in
        [(0, 2), (0, 3), (0, 4), (1, 5)].into_iter().enumerate()
    {
        entities.push(OwnedTestEntity::new(
            190,
            0,
            format!("{label}S{index}"),
            "00010000",
            format!(
                "190,{},{};",
                sequence(first + point_offset),
                sequence(first + normal_offset)
            ),
        ));
    }
    for (index, (start, end)) in [(0, 1), (0, 2), (0, 3), (1, 2), (1, 3), (2, 3)]
        .into_iter()
        .enumerate()
    {
        let a = vertices[start];
        let b = vertices[end];
        entities.push(OwnedTestEntity::new(
            110,
            0,
            format!("{label}E{index}"),
            "00010000",
            format!("110,{},{},{},{},{},{};", a[0], a[1], a[2], b[0], b[1], b[2]),
        ));
    }
    let vertex_list = sequence(entities.len());
    entities.push(OwnedTestEntity::new(
        502,
        1,
        format!("{label}VERT"),
        "00010000",
        format!(
            "502,4,{},{},{},{},{},{},{},{},{},{},{},{};",
            vertices[0][0],
            vertices[0][1],
            vertices[0][2],
            vertices[1][0],
            vertices[1][1],
            vertices[1][2],
            vertices[2][0],
            vertices[2][1],
            vertices[2][2],
            vertices[3][0],
            vertices[3][1],
            vertices[3][2]
        ),
    ));
    let edge_list = sequence(entities.len());
    let curve = |offset: usize| sequence(first + 10 + offset);
    entities.push(OwnedTestEntity::new(504, 1, format!("{label}EDGE"), "00010001", format!(
            "504,6,{}, {},1,{},2,{}, {},1,{},3,{}, {},1,{},4,{}, {},2,{},3,{}, {},2,{},4,{}, {},3,{},4;",
            curve(0), vertex_list, vertex_list,
            curve(1), vertex_list, vertex_list,
            curve(2), vertex_list, vertex_list,
            curve(3), vertex_list, vertex_list,
            curve(4), vertex_list, vertex_list,
            curve(5), vertex_list, vertex_list,
        ).replace(' ', "")));
    let mut loop_sequences = Vec::new();
    for (index, uses) in [
        [(2, 1), (4, 0), (1, 0)],
        [(1, 1), (5, 1), (3, 0)],
        [(3, 1), (6, 0), (2, 0)],
        [(4, 1), (6, 1), (5, 0)],
    ]
    .into_iter()
    .enumerate()
    {
        let loop_sequence = sequence(entities.len());
        loop_sequences.push(loop_sequence);
        entities.push(OwnedTestEntity::new(
            508,
            1,
            format!("{label}L{index}"),
            "00010000",
            format!(
                "508,3,0,{edge_list},{}, {},0,0,{edge_list},{}, {},0,0,{edge_list},{}, {},0;",
                uses[0].0, uses[0].1, uses[1].0, uses[1].1, uses[2].0, uses[2].1
            )
            .replace(' ', ""),
        ));
    }
    let mut face_sequences = Vec::new();
    for (index, loop_sequence) in loop_sequences.into_iter().enumerate() {
        let face_sequence = sequence(entities.len());
        face_sequences.push(face_sequence);
        entities.push(OwnedTestEntity::new(
            510,
            1,
            format!("{label}F{index}"),
            "00010000",
            format!("510,{},1,1,{loop_sequence};", sequence(first + 6 + index)),
        ));
    }
    let shell = sequence(entities.len());
    entities.push(OwnedTestEntity::new(
        514,
        1,
        format!("{label}SH"),
        "00010000",
        format!(
            "514,4,{},1,{},1,{},1,{},1;",
            face_sequences[0], face_sequences[1], face_sequences[2], face_sequences[3]
        ),
    ));
    shell
}

pub(crate) fn explicit_void_solid_file() -> (Vec<u8>, u32, u32, u32) {
    let mut entities = Vec::new();
    let outer = append_tetrahedral_shell(&mut entities, "OUT", [0.0, 0.0, 0.0], 4.0);
    let void = append_tetrahedral_shell(&mut entities, "VOID", [0.5, 0.5, 0.5], 0.5);
    let solid = u32::try_from(entities.len() * 2 + 1).unwrap();
    entities.push(OwnedTestEntity::new(
        186,
        0,
        "VOIDBODY",
        "00000000",
        format!("186,{outer},1,1,{void},0;"),
    ));

    (owned_test_file(&entities), solid, outer, void)
}
