// SPDX-License-Identifier: Apache-2.0
//! ACIS text layouts with versioned base fields and geometry tails.
#![cfg_attr(
    not(test),
    deny(
        clippy::arithmetic_side_effects,
        clippy::disallowed_methods,
        clippy::indexing_slicing
    )
)]

use super::{take_slot, Cur, Prim, Slot, Token, TypedRecordFailure};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::reference::ReferenceRule;
use cadmpeg_ir::scalar::UnitVector3;
use Slot::{DLen, DLenSentinel, OptB, Sense, Sides, Sub, UvSense, VLen, VUnit, B, D, L, P, R, S};

pub(super) fn cache_tail(
    cur: &mut Cur<'_, '_, '_>,
    out: &mut Vec<Token>,
    surface: bool,
) -> Option<()> {
    if matches!(cur.peek(), Some(Prim::Word(word)) if word == "full") {
        cur.word_is("full")?;
        cur.push_token(out, Token::Enum(0));
    }
    if surface {
        super::bs_surface_block(cur, out)?;
    } else {
        super::bs_curve_block(cur, super::BsKind::Model, out)?;
    }
    let tolerance = cur.num()?;
    let tolerance = cur.length(tolerance)?;
    cur.push_token(out, Token::Double(tolerance));
    while !matches!(cur.peek()?, Prim::Close) {
        if matches!(cur.peek(), Some(Prim::Open)) {
            super::type_subtype(cur, out)?;
        } else {
            let prim = cur.bump()?;
            cur.push_lexical_token(out, prim);
        }
    }
    Some(())
}

pub(super) fn type_record(
    ctx: &DecodeContext<'_>,
    head: &str,
    prims: &[Prim],
    scale: f64,
    save_format: u32,
    out: &mut Vec<Token>,
) -> Result<Option<bool>, TypedRecordFailure> {
    let shapes: &[&[Slot]] = match head {
        "body" | "lump" | "loop" => &[&[R, R, R]],
        "wire" => &[&[R, R, R, R, B]],
        "shell" if save_format < 107 => &[&[R, R, R, R]],
        "shell" | "subshell" => &[&[R, R, R, R, R]],
        "face" if save_format < 105 => &[&[R, R, R, R, R, Sense]],
        "face" => &[
            &[R, R, R, R, R, Sense, Sides],
            &[R, R, R, R, R, Sense, Sides, B],
        ],
        "coedge" => &[&[R, R, R, R, Sense, R, R]],
        "tcoedge" => &[&[R, R, R, R, Sense, R, R, D, D]],
        "edge" if save_format < 500 => &[&[R, R, R, R, Sense]],
        "edge" if save_format < 600 => &[&[R, D, R, D, R, R, Sense], &[R, D, R, D, R, R, Sense, S]],
        "edge" => &[&[R, D, R, D, R, R, Sense, S]],
        "tedge" if save_format < 500 => &[&[R, R, R, R, Sense, DLen]],
        "tedge" if save_format < 600 => &[
            &[R, D, R, D, R, R, Sense, DLen],
            &[R, D, R, D, R, R, Sense, S, DLen],
        ],
        "tedge" => &[
            &[R, D, R, D, R, R, Sense, S, DLen],
            &[R, D, R, D, R, R, Sense, S, DLen, L],
            &[R, D, R, D, R, R, Sense, S, DLen, L, L],
        ],
        "vertex" => &[&[R, R]],
        "tvertex" => &[&[R, R, DLenSentinel]],
        "point" => &[&[P]],
        "transform" => &[&[VUnit, VUnit, VUnit, VLen, D, B, B, B]],
        "plane" if save_format < 103 => &[&[P, VUnit]],
        "plane" => &[&[P, VUnit, VUnit, UvSense]],
        "straight" => &[&[P, VLen]],
        "ellipse" => &[&[P, VUnit, VLen, D]],
        "sphere" if save_format < 103 => &[&[P, DLen]],
        "sphere" => &[&[P, DLen, VUnit, VUnit, UvSense]],
        "torus" => &[&[P, VUnit, DLen, DLen, VUnit, UvSense]],
        "cone" => &[&[P, VUnit, VLen, D, OptB, OptB, D, D, DLen, Sense]],
        "spline" => &[&[Sense, Sub]],
        "intcurve" => &[&[Sense, Sub]],
        "pcurve" => &[&[L, R, D, D], &[L, Sense, Sub, D, D]],
        _ => return Ok(None),
    };
    for slots in shapes {
        let mut cur = Cur {
            prims,
            pos: 0,
            scale,
            save_format,
            failure: None,
            resource: None,
            ctx,
            used_legacy_cache_tail: false,
        };
        out.clear();
        let matched = (|| {
            take_slot(&mut cur, R, out)?;
            cur.push_token(out, Token::Long(-1));
            if head != "transform" {
                cur.push_token(out, Token::Ref(-1));
            }
            for (index, slot) in slots.iter().enumerate() {
                if head == "cone" && index == 4 && save_format < 106 {
                    cur.push_token(out, Token::False);
                    cur.push_token(out, Token::False);
                    continue;
                }
                if head == "cone" && index == 5 && save_format < 106 {
                    continue;
                }
                if head == "cone" && save_format < 103 && slots.len().checked_sub(1) == Some(index)
                {
                    cur.push_token(out, Token::False);
                    continue;
                }
                if head == "cone" && save_format < 400 && matches!(slot, DLen) {
                    // These saves store no U scale. It is the magnitude of the
                    // major-axis vector, the last vector typed so far
                    // (asm.md §7.5).
                    let major = out.iter().rev().find_map(|token| match token {
                        Token::Vector3(vector) => Some(*vector),
                        _ => None,
                    })?;
                    let [mx, my, mz] = major;
                    cur.push_token(out, Token::Double(mx.hypot(my).hypot(mz)));
                    continue;
                }
                if matches!(head, "coedge" | "tcoedge")
                    && matches!(slot, Sense)
                    && matches!(cur.peek(), Some(Prim::Integer(_)))
                {
                    let flag = cur.long()?;
                    cur.push_token(
                        out,
                        match flag {
                            0 => Token::False,
                            1 => Token::True,
                            _ => return None,
                        },
                    );
                } else if matches!(head, "edge" | "tedge")
                    && matches!(slot, S)
                    && matches!(cur.peek(), Some(Prim::Word(_)))
                {
                    let text = cur.word()?;
                    cur.push_text_token(out, text, true);
                } else {
                    take_slot(&mut cur, *slot, out)?;
                }
                if matches!(head, "edge" | "tedge") && save_format < 500 && index < 2 {
                    cur.push_token(out, Token::False);
                }
                if head == "shell" && save_format < 107 && index == 2 {
                    cur.push_token(out, Token::Ref(-1));
                }
            }
            if head == "face" && save_format < 105 {
                cur.push_token(out, Token::False);
            }
            if head == "plane" && save_format < 103 {
                let Some(Token::Vector3([x, y, z])) = out.last() else {
                    return None;
                };
                let reference =
                    UnitVector3::normalized(Vector3::new(*x, *y, *z)).map_or([0.0; 3], |normal| {
                        <[f64; 3]>::from(*ReferenceRule::ACIS_PLANE.direction(normal).as_raw())
                    });
                cur.push_token(out, Token::Vector3(reference));
                cur.push_token(out, Token::False);
            }
            if head == "sphere" && save_format < 103 {
                cur.push_token(out, Token::Vector3([1.0, 0.0, 0.0]));
                cur.push_token(out, Token::Vector3([0.0, 0.0, 1.0]));
                cur.push_token(out, Token::False);
            }
            let bounds = match head {
                "straight" | "ellipse" | "intcurve" => 2,
                "plane" | "sphere" | "torus" | "cone" | "spline" => 4,
                _ => 0,
            };
            for _ in 0..bounds {
                if save_format < 106 {
                    cur.push_token(out, Token::False);
                } else {
                    cur.opt_bound(out)?;
                }
            }
            cur.done().then_some(())
        })()
        .is_some();
        match (cur.resource, cur.failure) {
            (Some(error), _) => return Err(TypedRecordFailure::Resource(error)),
            (_, Some(error)) => return Err(TypedRecordFailure::Type(error)),
            _ if matched => return Ok(Some(cur.used_legacy_cache_tail)),
            _ => {}
        }
    }
    Ok(None)
}

pub(super) fn type_extended_record(
    ctx: &DecodeContext<'_>,
    head: &str,
    prims: &[Prim],
    scale: f64,
    save_format: u32,
    out: &mut Vec<Token>,
    removed: &mut crate::sab::ExtendedBaseRemoval,
) -> Result<Option<bool>, TypedRecordFailure> {
    if !matches!(prims.get(2), Some(Prim::Integer(_)))
        || !matches!(prims.get(3), Some(Prim::Ref(_)))
    {
        return Ok(None);
    }
    for slots in super::head_shapes(head) {
        let mut cur = Cur {
            prims,
            pos: 0,
            scale,
            save_format,
            failure: None,
            resource: None,
            ctx,
            used_legacy_cache_tail: false,
        };
        out.clear();
        let mut base_value = None;
        let mut body_value = None;
        let matched = (|| {
            take_slot(&mut cur, R, out)?;
            take_slot(&mut cur, L, out)?;
            base_value = Some(cur.long()?);
            take_slot(&mut cur, R, out)?;
            if head == "body" && matches!(cur.peek(), Some(Prim::Integer(_))) {
                body_value = Some(cur.long()?);
            }
            for slot in slots.get(3..)? {
                if matches!(head, "edge" | "tedge")
                    && matches!(slot, S)
                    && matches!(cur.peek(), Some(Prim::Word(_)))
                {
                    let text = cur.word()?;
                    cur.push_text_token(out, text, true);
                } else {
                    take_slot(&mut cur, *slot, out)?;
                }
            }
            while let Some(prim) = cur.bump() {
                cur.push_lexical_token(out, prim);
            }
            Some(())
        })()
        .is_some();
        match (cur.resource, cur.failure) {
            (Some(error), _) => return Err(TypedRecordFailure::Resource(error)),
            (_, Some(error)) => return Err(TypedRecordFailure::Type(error)),
            _ if matched => {
                if let Some(value) = base_value {
                    removed.record_base(value);
                }
                if let Some(value) = body_value {
                    removed.record_body(value);
                }
                return Ok(Some(cur.used_legacy_cache_tail));
            }
            _ => {}
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests;
