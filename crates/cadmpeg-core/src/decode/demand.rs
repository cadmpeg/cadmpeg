// SPDX-License-Identifier: Apache-2.0
//! What a consumer reads from a decode, and what a document says it lacks.

use std::collections::BTreeSet;
use std::fmt;

#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::DecodeDepth;
use crate::text::{NonBlankString, StaticCodecId};

/// A product of a decode that a consumer may not read, so a decoder may skip
/// it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum Product {
    /// The per-state models of a design's evaluations. A decode below
    /// [`DecodeDepth::Design`] holds none.
    StoredStates,
    /// Modeling features, sketches, profiles and history bindings. A design
    /// without these keeps its model, assembly joints and rigid groups, user
    /// and joint parameters and active configurations.
    ModelingHistory,
}

impl Product {
    /// Every product, in declaration order.
    pub const ALL: [Self; 2] = [Self::StoredStates, Self::ModelingHistory];

    /// The wire name of this product.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::StoredStates => "stored_states",
            Self::ModelingHistory => "modeling_history",
        }
    }

    /// The product with wire name `name`.
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|product| product.as_str() == name)
    }

    /// Whether a decode at `depth` holds this product.
    const fn held_at(self, depth: DecodeDepth) -> bool {
        match self {
            Self::StoredStates | Self::ModelingHistory => matches!(depth, DecodeDepth::Design),
        }
    }

    const fn bit(self) -> u8 {
        match self {
            Self::StoredStates => 1,
            Self::ModelingHistory => 1 << 1,
        }
    }

    const fn implied_skips(self) -> u8 {
        match self {
            Self::StoredStates => self.bit(),
            Self::ModelingHistory => self.bit() | Self::StoredStates.bit(),
        }
    }
}

impl fmt::Display for Product {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(self.as_str())
    }
}

/// The native namespaces a consumer reads, independent of neutral products.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum NativeDemand {
    /// Read every namespace.
    #[default]
    All,
    /// Read only this codec's namespace.
    Format(StaticCodecId),
    /// Read no native namespace.
    None,
}

impl NativeDemand {
    /// Whether the consumer reads the namespace of `codec`.
    #[must_use]
    pub fn wants(self, codec: &str) -> bool {
        match self {
            Self::All => true,
            Self::Format(id) => id.as_str() == codec,
            Self::None => false,
        }
    }
}

/// The depth, products and native namespaces a consumer reads.
///
/// The value stores what is skipped, so [`Self::at`] skips nothing and means
/// what its depth means. A product the depth does not hold is never
/// delivered: [`Self::wants`] answers `false` for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DecodeDemand {
    depth: DecodeDepth,
    skipped: u8,
    native: NativeDemand,
}

impl DecodeDemand {
    /// Everything `depth` holds.
    #[must_use]
    pub const fn at(depth: DecodeDepth) -> Self {
        Self {
            depth,
            skipped: 0,
            native: NativeDemand::All,
        }
    }

    /// Everything: [`DecodeDepth::Design`] with no product skipped.
    #[must_use]
    pub const fn everything() -> Self {
        Self::at(DecodeDepth::Design)
    }

    /// This demand without `product`. A product the depth does not hold
    /// leaves the demand as it is. Skipping modeling history also skips
    /// the stored states of that history.
    #[must_use]
    pub const fn without(self, product: Product) -> Self {
        if !product.held_at(self.depth) {
            return self;
        }
        Self {
            skipped: self.skipped | product.implied_skips(),
            ..self
        }
    }

    /// Select the native namespaces to read.
    #[must_use]
    pub const fn with_native(self, native: NativeDemand) -> Self {
        Self { native, ..self }
    }

    /// The native namespaces this demand reads.
    #[must_use]
    pub const fn native(self) -> NativeDemand {
        self.native
    }

    /// Whether this demand reads the namespace of `codec`.
    #[must_use]
    pub fn wants_native(self, codec: &str) -> bool {
        self.native.wants(codec)
    }

    /// The depth this demand reads.
    #[must_use]
    pub const fn depth(self) -> DecodeDepth {
        self.depth
    }

    /// Whether this demand reads `product`.
    #[must_use]
    pub const fn wants(self, product: Product) -> bool {
        product.held_at(self.depth) && self.skipped & product.bit() == 0
    }
}

impl Default for DecodeDemand {
    fn default() -> Self {
        Self::everything()
    }
}

impl From<DecodeDepth> for DecodeDemand {
    fn from(depth: DecodeDepth) -> Self {
        Self::at(depth)
    }
}

/// A product a document does not hold because its decode skipped it.
///
/// The wire spelling is the product's name. A name this build does not know
/// reads as [`Self::Unknown`] and writes back as read, so a later product is
/// an additive change: a reader that needs a product treats an unknown name
/// as a partial document it cannot name.
#[derive(Debug, Clone)]
pub enum Omitted {
    /// A product this build knows.
    Product(Product),
    /// A product this build does not know, by its name.
    Unknown(NonBlankString),
}

impl Omitted {
    /// The wire name.
    #[must_use]
    pub fn name(&self) -> &str {
        match self {
            Self::Product(product) => product.as_str(),
            Self::Unknown(name) => name.as_str(),
        }
    }
}

impl From<Product> for Omitted {
    fn from(product: Product) -> Self {
        Self::Product(product)
    }
}

impl PartialEq for Omitted {
    fn eq(&self, other: &Self) -> bool {
        self.name() == other.name()
    }
}

impl Eq for Omitted {}

impl std::hash::Hash for Omitted {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.name().hash(state);
    }
}

impl PartialOrd for Omitted {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Omitted {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.name().cmp(other.name())
    }
}

impl fmt::Display for Omitted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(self.name())
    }
}

impl Serialize for Omitted {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.name())
    }
}

impl<'de> Deserialize<'de> for Omitted {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let name = NonBlankString::deserialize(deserializer)?;
        Ok(Product::named(name.as_str()).map_or(Self::Unknown(name), Self::Product))
    }
}

#[cfg(feature = "schema")]
impl JsonSchema for Omitted {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "Omitted".into()
    }

    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        let mut schema = NonBlankString::json_schema(generator);
        schema.insert(
            "description".to_owned(),
            "The name of a product the decode skipped: `stored_states`, `modeling_history`, or a name a later \
             release adds, which a reader keeps."
                .into(),
        );
        schema
    }
}

/// The products a document does not hold because its decode skipped them,
/// sorted by name. A document that omits nothing writes no list, so the
/// wire list is never empty.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct Omissions(#[serde(with = "crate::distinct_keys::set")] BTreeSet<Omitted>);

impl<'de> Deserialize<'de> for Omissions {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let omitted = crate::distinct_keys::set::deserialize(deserializer)?;
        if BTreeSet::is_empty(&omitted) {
            return Err(serde::de::Error::custom(
                "an empty omission list is written as no member",
            ));
        }
        Ok(Self(omitted))
    }
}

#[cfg(feature = "schema")]
impl JsonSchema for Omissions {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "Omissions".into()
    }

    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "description": "The products a document does not hold because its decode skipped \
                them, sorted by name. A document that omits nothing writes no list.",
            "type": "array",
            "uniqueItems": true,
            "minItems": 1,
            "items": generator.subschema_for::<Omitted>(),
        })
    }
}

impl Omissions {
    /// No omission.
    #[must_use]
    pub const fn new() -> Self {
        Self(BTreeSet::new())
    }

    /// Whether the document omits nothing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Adds `omitted`, returning whether it was absent.
    pub fn insert(&mut self, omitted: impl Into<Omitted>) -> bool {
        self.0.insert(omitted.into())
    }

    /// Whether the document omits `product`.
    #[must_use]
    pub fn contains(&self, product: Product) -> bool {
        self.0.contains(&Omitted::Product(product))
    }

    /// The omissions, sorted by name.
    pub fn iter(&self) -> impl Iterator<Item = &Omitted> {
        self.0.iter()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        DecodeDemand, DecodeDepth, NativeDemand, Omissions, Omitted, Product, StaticCodecId,
    };

    #[test]
    fn skipping_modeling_history_also_skips_stored_states() {
        let full = DecodeDemand::everything();
        let history = Product::ModelingHistory;
        assert!(full.without(Product::StoredStates).wants(history));
        let demand = full.without(history);
        assert_eq!(demand.depth(), DecodeDepth::Design);
        assert!(!demand.wants(history));
        assert!(!demand.wants(Product::StoredStates));
        assert_eq!(demand, demand.without(Product::StoredStates));
        for depth in [DecodeDepth::Geometry, DecodeDepth::Container] {
            let shallow = DecodeDemand::at(depth);
            assert!(!shallow.wants(history));
            assert_eq!(shallow.without(history), shallow);
        }
    }

    #[test]
    fn native_selection_is_independent_of_depth_and_products() {
        let full = DecodeDemand::everything();
        assert_eq!(full.native(), NativeDemand::All);
        assert!(full.wants_native("f3d"));
        let native = NativeDemand::Format(StaticCodecId::new("f3d").unwrap());
        let demand = full.with_native(native).without(Product::ModelingHistory);
        assert_eq!(demand.native(), native);
        assert!(demand.wants_native("f3d"));
        assert!(!demand.wants_native("fcstd"));
        let none = full.with_native(NativeDemand::None);
        assert!(!none.wants_native("f3d"));
        assert!(none.wants(Product::StoredStates));
        assert!(DecodeDemand::at(DecodeDepth::Geometry)
            .with_native(native)
            .wants_native("f3d"));
    }

    #[test]
    fn a_depth_demand_wants_every_product_its_depth_holds() {
        assert!(DecodeDemand::everything().wants(Product::StoredStates));
        assert_eq!(DecodeDemand::default(), DecodeDemand::everything());
        let geometry = DecodeDemand::at(DecodeDepth::Geometry);
        assert!(!geometry.wants(Product::StoredStates));
        assert!(!DecodeDemand::at(DecodeDepth::Container).wants(Product::StoredStates));
        assert_eq!(DecodeDemand::from(DecodeDepth::Geometry), geometry);
    }

    #[test]
    fn without_skips_one_product_and_keeps_the_depth() {
        let demand = DecodeDemand::everything().without(Product::StoredStates);
        assert_eq!(demand.depth(), DecodeDepth::Design);
        assert!(!demand.wants(Product::StoredStates));
        assert_eq!(
            DecodeDemand::at(DecodeDepth::Design).without(Product::StoredStates),
            demand
        );
        assert_eq!(demand.without(Product::StoredStates), demand);
        assert_ne!(demand, DecodeDemand::everything());
        let geometry = DecodeDemand::at(DecodeDepth::Geometry);
        assert_eq!(geometry.without(Product::StoredStates), geometry);
    }

    #[test]
    fn product_names_read_back() {
        for product in Product::ALL {
            assert_eq!(Product::named(product.as_str()), Some(product));
        }
        assert_eq!(Product::named("display_meshes"), None);
    }

    #[test]
    fn omissions_keep_an_unknown_name_and_sort_by_name() {
        let wire = r#"["display_meshes","modeling_history","stored_states"]"#;
        let read: Omissions = serde_json::from_str(wire).expect("omissions read");
        assert!(read.contains(Product::StoredStates));
        assert!(read.contains(Product::ModelingHistory));
        assert!(read.iter().any(
            |omitted| matches!(omitted, Omitted::Unknown(name) if name.as_str() == "display_meshes")
        ));
        assert_eq!(serde_json::to_string(&read).expect("omissions write"), wire);
        for refused in [
            r#"["stored_states","display_meshes"]"#,
            r#"[" "]"#,
            r"[1]",
            "[]",
        ] {
            assert!(
                serde_json::from_str::<Omissions>(refused).is_err(),
                "{refused}"
            );
        }
    }
}
