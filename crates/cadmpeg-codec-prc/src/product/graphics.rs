// SPDX-License-Identifier: Apache-2.0
//! Inherited graphics state of the product tree that decides visibility: show
//! and removed bits, layer, and the layer rules of active filters.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeSet;

use crate::model::common::GraphicsContent;
use crate::model::tree::Filter;

/// Graphics behaviour bits (ISO 14739-1 Table 33).
pub(super) const GFX_SHOW: u16 = 0x0001;
pub(super) const GFX_SON_HERIT_SHOW: u16 = 0x0002;
pub(super) const GFX_FATHER_HERIT_SHOW: u16 = 0x0004;
pub(super) const GFX_SON_HERIT_LAYER: u16 = 0x0020;
pub(super) const GFX_FATHER_HERIT_LAYER: u16 = 0x0040;
pub(super) const GFX_REMOVED: u16 = 0x2000;

/// `GraphicsContent.behavior_bit_field`: the son keeps its own color.
const SON_HERIT_COLOR: u32 = 0x0008;
/// The father's color holds over its sons.
const FATHER_HERIT_COLOR: u32 = 0x0010;
/// The son keeps its own transparency.
const SON_HERIT_TRANSPARENCY: u32 = 0x0080;
const FATHER_HERIT_TRANSPARENCY: u32 = 0x0100;
/// The son keeps its own line pattern.
const SON_HERIT_LINE_PATTERN: u32 = 0x0200;
const FATHER_HERIT_LINE_PATTERN: u32 = 0x0400;
/// The son keeps its own line width.
const SON_HERIT_LINE_WIDTH: u32 = 0x0800;
const FATHER_HERIT_LINE_WIDTH: u32 = 0x1000;

/// One entry of the style table of one file structure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct StyleRef {
    pub(crate) fs: usize,
    /// One-based index into the style table; zero states no style.
    pub(crate) style: u32,
}

/// The style each graphics property of one entity comes from, after
/// inheritance through its fathers.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Channels {
    pub(crate) color: Option<StyleRef>,
    pub(crate) transparency: Option<StyleRef>,
    pub(crate) line_pattern: Option<StyleRef>,
    pub(crate) line_width: Option<StyleRef>,
    /// For colour, transparency, line pattern and line width in this order:
    /// a father states that its property holds over its sons.
    forced: [bool; 4],
}

impl Channels {
    /// Whether a father's color holds over its sons.
    pub(crate) fn color_forced(&self) -> bool {
        self.forced[0]
    }

    /// Applies the style that one entity of file structure `fs` states, with
    /// its behaviour bits, below what these channels already hold. A property
    /// takes the entity's style unless a father's holds over it and the entity
    /// does not keep its own.
    pub(crate) fn apply(&mut self, fs: usize, style: u32, behaviour: u32) {
        if style == 0 {
            return;
        }
        let own = StyleRef { fs, style };
        let [color_forced, transparency_forced, pattern_forced, width_forced] = &mut self.forced;
        for (slot, forced, son, father) in [
            (
                &mut self.color,
                color_forced,
                SON_HERIT_COLOR,
                FATHER_HERIT_COLOR,
            ),
            (
                &mut self.transparency,
                transparency_forced,
                SON_HERIT_TRANSPARENCY,
                FATHER_HERIT_TRANSPARENCY,
            ),
            (
                &mut self.line_pattern,
                pattern_forced,
                SON_HERIT_LINE_PATTERN,
                FATHER_HERIT_LINE_PATTERN,
            ),
            (
                &mut self.line_width,
                width_forced,
                SON_HERIT_LINE_WIDTH,
                FATHER_HERIT_LINE_WIDTH,
            ),
        ] {
            if !*forced || behaviour & son != 0 {
                *slot = Some(own);
                *forced = behaviour & (son | father) == father;
            }
        }
    }

    /// Replaces every property with the style of an ancestor's override.
    pub(crate) fn replace(&mut self, fs: usize, style: u32) {
        if style == 0 {
            return;
        }
        let own = Some(StyleRef { fs, style });
        *self = Self {
            color: own,
            transparency: own,
            line_pattern: own,
            line_width: own,
            forced: [true; 4],
        };
    }
}

impl Channels {
    /// Whether any property has a style.
    pub(crate) fn states_a_style(&self) -> bool {
        self.color.is_some()
            || self.transparency.is_some()
            || self.line_pattern.is_some()
            || self.line_width.is_some()
    }
}

/// State handed down from an occurrence to what it places.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Graphics {
    /// File structure and biased layer index in force, `(0, 0)` when none.
    pub(crate) layer: (usize, u32),
    layer_forced: bool,
    /// Show bit of the lowest entity whose bit overrides its ancestors.
    son_show: Option<bool>,
    /// Show bit of the highest entity whose bit overrides its descendants.
    father_show: Option<bool>,
    /// Set by the removed bit of the entity or of an ancestor.
    pub(crate) removed: bool,
    /// Set below a suppressed occurrence, a view, or a configuration that is
    /// not the default one.
    pub(crate) withheld: bool,
    /// The styles in force.
    pub(crate) channels: Channels,
}

impl Graphics {
    /// Applies the graphics of one entity of file structure `fs`.
    pub(crate) fn apply(&mut self, fs: usize, content: GraphicsContent) {
        let bits = content.behavior_bit_field;
        self.removed |= bits & GFX_REMOVED != 0;
        self.channels
            .apply(fs, content.biased_index_of_line_style, u32::from(bits));
        let layer = content.biased_layer_index;
        if layer != 0 && (!self.layer_forced || bits & GFX_SON_HERIT_LAYER != 0) {
            self.layer = (fs, layer);
            self.layer_forced =
                bits & (GFX_FATHER_HERIT_LAYER | GFX_SON_HERIT_LAYER) == GFX_FATHER_HERIT_LAYER;
        }
        let show = bits & GFX_SHOW != 0;
        if bits & GFX_SON_HERIT_SHOW != 0 {
            self.son_show = Some(show);
        } else if bits & GFX_FATHER_HERIT_SHOW != 0 && self.father_show.is_none() {
            self.father_show = Some(show);
        }
    }

    /// Whether an entity is shown, given whether its own show bit is set. An
    /// occurrence passes `true`: its clear show bit hides nothing unless an
    /// inheritance bit goes with it.
    pub(crate) fn shown(self, own_show: bool) -> bool {
        !self.removed && !self.withheld && self.son_show.or(self.father_show).unwrap_or(own_show)
    }

    /// The state without what hides an instance as a whole. An item of a
    /// shared definition takes this: the hiding instance states it itself.
    pub(crate) fn of_definition(mut self) -> Self {
        self.son_show = self.son_show.filter(|show| *show);
        self.father_show = self.father_show.filter(|show| *show);
        self.removed = false;
        self.withheld = false;
        // The occurrence binds its own styles.
        self.channels = Channels::default();
        self
    }
}

/// The layer rule of one active filter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LayerRule {
    inclusive: bool,
    layers: BTreeSet<u32>,
}

impl LayerRule {
    /// How many layers the rule names.
    pub(crate) fn len(&self) -> usize {
        self.layers.len()
    }

    /// The rule of `filter`, or `None` when it keeps every layer.
    pub(crate) fn of(filter: &Filter) -> Option<Self> {
        let rule = &filter.layers;
        if !filter.is_active || (rule.is_inclusive && rule.layers.is_empty()) {
            return None;
        }
        Some(Self {
            inclusive: rule.is_inclusive,
            layers: rule.layers.iter().copied().collect(),
        })
    }

    /// Whether the filter keeps an entity on the biased layer `layer`. An
    /// entity on no layer is kept.
    pub(crate) fn allows(&self, layer: u32) -> bool {
        layer
            .checked_sub(1)
            .is_none_or(|layer| self.layers.contains(&layer) == self.inclusive)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn content(layer: u32, bits: u16) -> GraphicsContent {
        GraphicsContent {
            biased_layer_index: layer,
            biased_index_of_line_style: 0,
            behavior_bit_field: bits,
        }
    }

    #[test]
    fn inheritance_bits_decide_between_father_and_son() {
        let mut state = Graphics::default();
        state.apply(
            0,
            content(2, GFX_FATHER_HERIT_LAYER | GFX_FATHER_HERIT_SHOW),
        );
        state.apply(1, content(3, GFX_SHOW));
        assert_eq!(state.layer, (0, 2));
        assert!(!state.shown(true));
        state.apply(
            1,
            content(4, GFX_SON_HERIT_LAYER | GFX_SON_HERIT_SHOW | GFX_SHOW),
        );
        assert_eq!(state.layer, (1, 4));
        assert!(state.shown(false));
    }

    #[test]
    fn hiding_an_instance_does_not_hide_the_shared_definition() {
        let mut state = Graphics::default();
        state.apply(0, content(0, GFX_FATHER_HERIT_SHOW | GFX_REMOVED));
        assert!(!state.shown(true));
        assert!(state.of_definition().shown(true));
    }
}
