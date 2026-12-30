// SPDX-License-Identifier: Apache-2.0
//! Closed support-envelope admission rules.

use crate::global::GlobalTable;

pub(crate) fn envelope_a_admits(entity_type: i64, form: i64, global_table: GlobalTable) -> bool {
    let admitted = if macro_instance_type(entity_type) {
        true
    } else {
        match entity_type {
            0 | 100 | 102 | 112 | 114 | 116 | 120 | 122 | 123 | 130 | 132 | 134 | 136 | 138
            | 140 | 141 | 142 | 143 | 144 | 150 | 152 | 154 | 156 | 158 | 160 | 164 | 168 | 182
            | 186 | 202 | 204 | 206 | 208 | 210 | 213 | 308 | 310 | 314 | 316 | 320 | 408 | 412
            | 414 | 420 => form == 0,
            306 => form == 0,
            146 | 148 => matches!(form, 0..=34),
            228 => matches!(form, 0..=3 | 5001..=9999),
            230 => matches!(form, 0..=1),
            212 => general_note_form_admitted(form),
            104 => matches!(form, 0..=3),
            106 => matches!(form, 1..=3 | 11..=13 | 20..=21 | 31..=38 | 40 | 63),
            108 => matches!(form, -1..=1),
            110 => matches!(form, 0..=2),
            118 | 162 | 180 | 184 | 190 | 192 | 194 | 196 | 198 | 312 | 404 | 410 | 422 | 430 => {
                matches!(form, 0..=1)
            }
            125 => matches!(form, 0..=4),
            304 => matches!(form, 1..=2),
            124 => matches!(form, 0..=1 | 10..=12),
            126 => matches!(form, 0..=5),
            128 => matches!(form, 0..=9),
            216 => matches!(form, 0..=2),
            218 | 222 => matches!(form, 0..=1),
            220 => form == 0,
            214 => matches!(form, 1..=12),
            302 => matches!(form, 5001..=9999),
            322 => matches!(form, 0..=2),
            402 => matches!(form, 1 | 2 | 3..=8 | 9..=16 | 18..=21),
            406 => property_form_admitted(form),
            416 => matches!(form, 0..=4),
            418 => form == 0,
            502 | 504 | 508 | 510 => form == 1,
            514 => matches!(form, 1..=2),
            _ => false,
        }
    };
    admitted
        && match global_table {
            GlobalTable::V4_0 => envelope_a_v4_admits(entity_type, form),
            GlobalTable::V5_0 => envelope_a_v5_0_admits(entity_type, form),
            _ => true,
        }
}

pub(crate) const fn macro_instance_type(entity_type: i64) -> bool {
    matches!(entity_type, 600..=699 | 10_000..=99_999)
}

/// Whether the entity is a block, wedge, cylinder, cone, sphere, torus or
/// ellipsoid.
pub(crate) const fn primitive_solid_type(entity_type: i64) -> bool {
    matches!(entity_type, 150 | 152 | 154 | 156 | 158 | 160 | 168)
}

/// Whether a Boolean tree of `tree_form` combines an operand of `operand_type`.
/// Form 1 also admits a manifold solid boundary representation.
pub(crate) const fn boolean_operand_type(tree_form: i64, operand_type: i64) -> bool {
    primitive_solid_type(operand_type)
        || matches!(operand_type, 162 | 164 | 180 | 430)
        || (tree_form == 1 && operand_type == 186)
}

/// Whether a solid assembly of `assembly_form` holds an item of `item_type`.
/// An item is a Boolean operand or another assembly.
pub(crate) const fn assembly_item_type(assembly_form: i64, item_type: i64) -> bool {
    item_type == 184 || boolean_operand_type(assembly_form, item_type)
}

/// Whether a solid instance of `instance_form` places a solid of `target_type`.
pub(crate) const fn solid_instance_target_type(instance_form: i64, target_type: i64) -> bool {
    if instance_form == 1 {
        target_type == 186
    } else {
        assembly_item_type(instance_form, target_type)
    }
}

/// Whether the entity is a Type 402 group, ordered or not, with or without back
/// pointers.
pub(crate) const fn group_type(entity_type: i64, form: i64) -> bool {
    entity_type == 402 && matches!(form, 1 | 7 | 14 | 15)
}

/// Whether the entity is an annotation dimension.
pub(crate) const fn dimension_type(entity_type: i64) -> bool {
    matches!(entity_type, 202 | 206 | 216 | 218 | 220 | 222)
}

fn envelope_a_v4_admits(entity_type: i64, form: i64) -> bool {
    match entity_type {
        123 | 141 | 143 | 182 | 186 | 190 | 192 | 194 | 196 | 198 | 204 | 213 | 316 | 322 | 422
        | 502 | 504 | 508 | 510 | 514 => false,
        180 | 184 => form == 0,
        228 => matches!(form, 0..=3),
        230 => form == 0,
        110 => form == 0,
        118 => matches!(form, 0..=1),
        214 => matches!(form, 1..=11),
        216 => form == 0,
        218 => form == 0,
        402 => matches!(form, 1..=16 | 18),
        404 => form == 0,
        406 => matches!(form, 1..=18) || implementor_defined_form(form),
        410 => form == 0,
        416 => matches!(form, 0..=2),
        430 => form == 0,
        _ => true,
    }
}

fn envelope_a_v5_0_admits(entity_type: i64, form: i64) -> bool {
    if v4_appendix_i_compatibility_form(entity_type, form) {
        return false;
    }

    if envelope_a_v4_admits(entity_type, form) {
        return true;
    }

    match entity_type {
        141 | 143 | 182 | 204 | 213 | 316 => form == 0,
        214 => form == 12,
        216 => matches!(form, 1..=2),
        218 => form == 1,
        228 => implementor_defined_form(form),
        230 => form == 1,
        402 => form == 19,
        404 => form == 1,
        406 => matches!(form, 19..=26),
        410 => form == 1,
        416 => form == 3,
        322 => matches!(form, 0..=2),
        422 => matches!(form, 0..=1),
        _ => false,
    }
}

const fn v4_appendix_i_compatibility_form(entity_type: i64, form: i64) -> bool {
    matches!((entity_type, form), (402, 6 | 8 | 10 | 11) | (406, 4))
}

fn property_form_admitted(form: i64) -> bool {
    matches!(form, 1..=36) || implementor_defined_form(form)
}

pub(crate) fn implementor_defined_form(form: i64) -> bool {
    matches!(form, 5001..=9999)
}

pub(crate) fn general_note_form_admitted(form: i64) -> bool {
    matches!(form, 0..=8 | 100..=102 | 105)
}

/// Whether the entity is an admitted Type 212 General Note.
pub(crate) fn general_note_type(entity_type: i64, form: i64) -> bool {
    entity_type == 212 && general_note_form_admitted(form)
}

#[cfg(test)]
mod tests;

pub(crate) const COLOR_DEFINITION: (i64, &[i64]) = (314, &[0]);
pub(crate) const LINE_FONT_DEFINITION: (i64, &[i64]) = (304, &[1, 2]);

/// A Color Definition, which a color field can name.
pub(crate) fn color_definition_type(entity_type: i64, form: i64) -> bool {
    entity_type == COLOR_DEFINITION.0 && COLOR_DEFINITION.1.contains(&form)
}

/// A Line Font Definition, which a line font field can name.
pub(crate) fn line_font_definition_type(entity_type: i64, form: i64) -> bool {
    entity_type == LINE_FONT_DEFINITION.0 && LINE_FONT_DEFINITION.1.contains(&form)
}
