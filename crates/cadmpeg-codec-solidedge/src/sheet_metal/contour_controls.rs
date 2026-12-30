// SPDX-License-Identifier: Apache-2.0
//! Contour-flange variables and end controls (§15.5 and §15.9).

use cadmpeg_core::decode::View;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ops::sheet_metal::BendAllowance;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, FiniteReal};

use super::{code_of, millimetres, option_key, VariableObjects};
use crate::extents::{optional_slot, slot, FeatureSlots};
use crate::layout::{attached_contour_slots as attached, contour_slots as base, standard_relation};
use crate::psm::{Cluster, Object, TypeTable};
use crate::slots::ScalarSlot::Double;

pub(super) struct Reader<'a, 'b> {
    pub(super) cluster: &'a Cluster<'b>,
    pub(super) types: &'a TypeTable,
    pub(super) object: &'a Object<'b>,
    pub(super) end: usize,
    pub(super) options: NativeOptions,
    pub(super) unread: Vec<String>,
    pub(super) native: Vec<LossNote>,
    /// The bend allowance of a feature that does not follow the document.
    pub(super) allowance: Option<BendAllowance>,
}

impl Reader<'_, '_> {
    pub(super) fn double(&self, after: usize, what: &str) -> Result<f64, String> {
        FeatureSlots::new(self.cluster, self.types, self.object, self.end)
            .scalar(after, what, Double)
    }

    pub(super) fn take<T>(&mut self, value: Result<T, String>) -> Option<T> {
        match value {
            Ok(value) => Some(value),
            Err(reason) => {
                self.unread.push(reason);
                None
            }
        }
    }

    pub(super) fn code(&mut self, after: usize, name: &str) -> Option<i64> {
        let value = self.double(after, name).and_then(|value| {
            code_of(value).ok_or_else(|| format!("the {name} {value} is not a code"))
        });
        let code = self.take(value)?;
        if let Some(key) = option_key(name) {
            self.options
                .insert(key, NativeOption::Integer(Dimension::Literal(code)));
        }
        Some(code)
    }

    pub(super) fn keep_length(&mut self, name: &str, metres: f64) {
        if let (Some(key), Some(value)) = (option_key(name), millimetres(metres)) {
            self.options
                .insert(key, NativeOption::Length(Dimension::Literal(value)));
        } else {
            self.unread
                .push(format!("the {name} {metres} is not a finite length"));
        }
    }

    pub(super) fn follows(&self, after: usize, variable: Option<u32>) -> bool {
        let (Ok(own), Some(variable)) = (slot(self.object, self.end, after), variable) else {
            return false;
        };
        self.cluster.objects().any(|object| {
            object.bytes.len() == standard_relation::LEN
                && self.types.class_name(object.form, object.flags)
                    == Some("Assoc subsystem Standard Relation implementation")
                && View::u32_le_at(object.bytes, standard_relation::OWN_OBJECT) == Some(own)
                && View::u32_le_at(object.bytes, standard_relation::VARIABLE_OBJECT)
                    == Some(variable)
        })
    }

    /// Whether the bend method and its value follow the document (§15.5).
    pub(super) fn method(
        &mut self,
        attached: bool,
        variables: &VariableObjects,
        has_rule: bool,
    ) -> bool {
        let (method_at, factor_at, deduction_at, allowance_at) = if attached {
            (
                attached::BEND_METHOD,
                attached::NEUTRAL_FACTOR,
                attached::BEND_DEDUCTION,
                attached::BEND_ALLOWANCE,
            )
        } else {
            (
                base::BEND_METHOD,
                base::NEUTRAL_FACTOR,
                base::BEND_DEDUCTION,
                base::BEND_ALLOWANCE,
            )
        };
        let stored = match optional_slot(self.object, self.end, method_at) {
            Ok(method) => method.is_some(),
            Err(reason) => {
                self.unread.push(reason);
                return false;
            }
        };
        if !stored && variables[super::BEND_METHOD].is_none() {
            return true;
        }
        let method = self.code(method_at, "bend_method");
        let (after, variable, name) = match method {
            Some(0) => (factor_at, super::NEUTRAL_FACTOR, "neutral_factor"),
            Some(1) => (deduction_at, super::BEND_DEDUCTION, "bend_deduction"),
            Some(2) => (allowance_at, super::BEND_ALLOWANCE, "bend_allowance"),
            Some(code) => {
                self.unread
                    .push(format!("the bend method {code} is not 0, 1 or 2"));
                return false;
            }
            None => return false,
        };
        let value = self.double(after, name);
        let Some(value) = self.take(value) else {
            return false;
        };
        if variable == super::NEUTRAL_FACTOR {
            if let (Some(key), Some(factor)) = (option_key(name), FiniteReal::new(value)) {
                self.options
                    .insert(key, NativeOption::Real(Dimension::Literal(factor)));
            }
        } else {
            self.keep_length(name, value);
        }
        let inherited = has_rule
            && self.follows(method_at, variables[super::BEND_METHOD])
            && self.follows(after, variables[variable]);
        if !inherited {
            self.allowance = self
                .double(method_at, "bend_method")
                .ok()
                .and_then(|method| super::allowance(method, value));
            if self.allowance.is_none() {
                self.unread
                    .push(format!("the {name} {value} gives no bend allowance"));
            }
        }
        inherited
    }

    fn checked_code(&mut self, at: usize, name: &str, allowed: &[i64]) {
        if let Some(code) = self.code(at, name) {
            if !allowed.contains(&code) {
                self.unread.push(format!("unknown {name} {code}"));
            }
        }
    }

    fn keep_inactive_code(&mut self, after: usize, name: &str) {
        let value = self.double(after, name).and_then(|value| {
            let rounded = value.round();
            if value.is_finite()
                && rounded >= 0.0
                && rounded <= f64::from(i32::MAX)
                && crate::slots::is(value, rounded)
            {
                format!("{rounded:.0}")
                    .parse::<i64>()
                    .map_err(|_| format!("the {name} {value} is not a code"))
            } else {
                Err(format!("the {name} {value} is not a code"))
            }
        });
        if let (Some(code), Some(key)) = (self.take(value), option_key(name)) {
            self.options
                .insert(key, NativeOption::Integer(Dimension::Literal(code)));
        }
    }

    pub(super) fn miter(&mut self, attached: bool) {
        let position_at = if attached {
            attached::MITER_POSITION
        } else {
            base::MITER_POSITION
        };
        let Some(position) = self.code(position_at, "miter_position") else {
            return;
        };
        if position == 44 {
            if !attached {
                self.checked_code(base::MITER_VALUE_KIND_1, "miter_value_kind_1", &[78, 79]);
                self.checked_code(base::MITER_VALUE_KIND_2, "miter_value_kind_2", &[78, 79]);
                self.keep_inactive_code(base::MITER_CUT_TYPE, "miter_cut_type");
            }
            return;
        }
        let ends = match position {
            29 => "start",
            30 => "end",
            6 => "start and end",
            _ => "unknown ends",
        };
        self.unread.push(format!(
            "the miter at {ends} stays native; CADIR has no contour-flange miter"
        ));
        if ![29, 30, 6].contains(&position) {
            self.unread
                .push(format!("unknown miter position {position}"));
        }
        let (types, sides, angles) = if attached {
            (
                [attached::MITER_TYPE_1, attached::MITER_TYPE_2],
                [attached::MITER_SIDE_1, attached::MITER_SIDE_2],
                [attached::MITER_ANGLE_1, attached::MITER_ANGLE_2],
            )
        } else {
            (
                [base::MITER_TYPE_1, base::MITER_TYPE_2],
                [base::MITER_SIDE_1, base::MITER_SIDE_2],
                [base::MITER_ANGLE_1, base::MITER_ANGLE_2],
            )
        };
        for (index, name) in ["miter_type_1", "miter_type_2"].into_iter().enumerate() {
            self.checked_code(types[index], name, &[76, 77]);
        }
        for (index, name) in ["miter_side_1", "miter_side_2"].into_iter().enumerate() {
            self.checked_code(sides[index], name, &[1, 2]);
        }
        for (index, name) in ["miter_angle_1", "miter_angle_2"].into_iter().enumerate() {
            if !attached {
                let kind_at = [base::MITER_VALUE_KIND_1, base::MITER_VALUE_KIND_2][index];
                let kind_name = ["miter_value_kind_1", "miter_value_kind_2"][index];
                if !self
                    .code(kind_at, kind_name)
                    .is_some_and(|kind| [78, 79].contains(&kind))
                {
                    self.unread
                        .push(format!("the kind of {name} is not 78 or 79"));
                    continue;
                }
            }
            let value = self.double(angles[index], name).and_then(|value| {
                Angle::new(value).ok_or_else(|| format!("the {name} is not finite"))
            });
            if let (Some(value), Some(key)) = (self.take(value), option_key(name)) {
                self.options
                    .insert(key, NativeOption::Angle(Dimension::Literal(value)));
            }
        }
        if !attached {
            self.checked_code(base::MITER_CUT_TYPE, "miter_cut_type", &[76, 77, 80, 81]);
        }
    }
}
