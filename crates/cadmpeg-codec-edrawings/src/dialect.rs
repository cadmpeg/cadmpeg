// SPDX-License-Identifier: Apache-2.0
//! eDrawings dialect identity: which registry row a package is, and how it
//! was admitted.
//!
//! The discriminant is the stream version that the `eModel` comment line
//! declares (docs/formats/edrawings.md section 2). [`classify`] pins one
//! registry row per known version. A version outside the table, and an
//! `eModel` member whose comment line does not read, is `edrawings:unknown`,
//! admitted on the residual path and charged
//! [`EdrawingsLossCode::SourceDialectUnverified`]. The record walker reads
//! every stream from its `(major, minor)` version pair; an unreadable version
//! defaults to `19.10`.

use cadmpeg_core::dialect::DialectMatch;
use cadmpeg_ir::report::loss::LossNote;

use crate::loss::EdrawingsLossCode;
use crate::stream::StreamVersion;

#[path = "dialect/registry_ids.rs"]
pub(crate) mod registry_ids;
use self::registry_ids::{
    EDRAWINGS_HSF_18_00, EDRAWINGS_HSF_19_00, EDRAWINGS_HSF_19_10, EDRAWINGS_HSF_20_90,
    EDRAWINGS_UNKNOWN,
};

/// Key of the stream version in [`DialectMatch::declared`].
const DECLARED_HSF_VERSION: &str = "hsf_version";
/// The stream version of `edrawings:hsf-19-10`.
const VERSION_19_10: &str = "19.10";

/// The version of `edrawings:hsf-18-00`.
const VERSION_18_00: &str = "18.00";
/// The version of `edrawings:hsf-19-00`.
const VERSION_19_00: &str = "19.00";
/// The version of `edrawings:hsf-20-90`.
const VERSION_20_90: &str = "20.90";

/// The stream version pair that drives record rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Grammar {
    pub(crate) major: u16,
    pub(crate) minor: u16,
}

impl Grammar {
    /// Constructs a stream version pair.
    pub(crate) const fn new(major: u16, minor: u16) -> Self {
        Self { major, minor }
    }

    /// Extracts `(major, minor)` from the wrapper's parsed version, falling
    /// back to `19.10` when absent.
    pub(crate) fn from_version(version: Option<&StreamVersion>) -> Self {
        match version {
            Some(version) => {
                let (major, minor) = version.pair();
                Self::new(major, minor)
            }
            None => Self::new(19, 10),
        }
    }

    /// Returns `(major, minor)`.
    pub(crate) const fn version(self) -> (u16, u16) {
        (self.major, self.minor)
    }

    /// Whether scene collection uses the `SolidWorks` material, default
    /// visibility, and default display-state rules.
    pub(crate) const fn solidworks_layout(self) -> bool {
        matches!(self.version(), (18 | 19, 0))
    }
}

/// A completed classification whose recovery state cannot drift from its match.
pub(crate) struct DialectClassification(State, Grammar);

enum State {
    /// A known stream version and the admitted identity it produced.
    Admitted(DialectMatch),
    /// No known stream version: the residual identity.
    Residual(DialectMatch),
}

/// Classifies a package from the stream version of its `eModel` member, when
/// the comment line read. The single construction path for a
/// [`DialectMatch`] in this codec.
pub(crate) fn classify(version: Option<&StreamVersion>) -> DialectClassification {
    let grammar = Grammar::from_version(version);
    match version {
        Some(version) if version.text() == VERSION_19_10 => DialectClassification(
            State::Admitted(
                DialectMatch::admitted(EDRAWINGS_HSF_19_10).with_declared_entry(
                    cadmpeg_core::nonblank_const!(DECLARED_HSF_VERSION),
                    version.text(),
                ),
            ),
            grammar,
        ),
        Some(version) if version.text() == VERSION_18_00 => DialectClassification(
            State::Admitted(
                DialectMatch::admitted(EDRAWINGS_HSF_18_00).with_declared_entry(
                    cadmpeg_core::nonblank_const!(DECLARED_HSF_VERSION),
                    version.text(),
                ),
            ),
            grammar,
        ),
        Some(version) if version.text() == VERSION_19_00 => DialectClassification(
            State::Admitted(
                DialectMatch::admitted(EDRAWINGS_HSF_19_00).with_declared_entry(
                    cadmpeg_core::nonblank_const!(DECLARED_HSF_VERSION),
                    version.text(),
                ),
            ),
            grammar,
        ),
        Some(version) if version.text() == VERSION_20_90 => DialectClassification(
            State::Admitted(
                DialectMatch::admitted(EDRAWINGS_HSF_20_90).with_declared_entry(
                    cadmpeg_core::nonblank_const!(DECLARED_HSF_VERSION),
                    version.text(),
                ),
            ),
            grammar,
        ),
        Some(version) => DialectClassification(
            State::Residual(
                DialectMatch::residual(EDRAWINGS_UNKNOWN).with_declared_entry(
                    cadmpeg_core::nonblank_const!(DECLARED_HSF_VERSION),
                    version.text(),
                ),
            ),
            grammar,
        ),
        None => DialectClassification(
            State::Residual(DialectMatch::residual(EDRAWINGS_UNKNOWN)),
            grammar,
        ),
    }
}

impl DialectClassification {
    /// The record rules of the stream.
    pub(crate) const fn grammar(&self) -> Grammar {
        self.1
    }

    pub(crate) fn into_matched(self) -> DialectMatch {
        match self.0 {
            State::Admitted(matched) | State::Residual(matched) => matched,
        }
    }

    /// The loss charged exactly for the residual state.
    pub(crate) fn loss(&self) -> Option<LossNote> {
        match self.0 {
            State::Admitted(_) => None,
            State::Residual(_) => Some(EdrawingsLossCode::SourceDialectUnverified.note(
                "the eModel member declares no known stream version; the package was read \
                 without a declared stream grammar",
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::View;
    use cadmpeg_core::dialect::{Admission, DialectId};

    use super::registry_ids::{
        EDRAWINGS_HSF_18_00, EDRAWINGS_HSF_19_00, EDRAWINGS_HSF_19_10, EDRAWINGS_HSF_20_90,
        EDRAWINGS_UNKNOWN,
    };
    use super::{classify, Grammar};
    use crate::loss::EdrawingsLossCode;
    use crate::stream::read_wrapper;
    use crate::test_support::emodel_with;

    fn version(text: &str) -> crate::stream::StreamVersion {
        let member = emodel_with(text, &[], &[], &[]);
        read_wrapper(View::over_retained(&member)).unwrap().version
    }

    /// Asserts that `text` is admitted without loss as `dialect` under its
    /// declared version, and returns the grammar that reads it.
    #[track_caller]
    fn admitted(text: &str, dialect: &DialectId) -> Grammar {
        let version = version(text);
        let classification = classify(Some(&version));
        assert!(classification.loss().is_none(), "version {text}");
        let grammar = classification.grammar();
        let matched = classification.into_matched();
        assert_eq!(matched.dialect(), dialect);
        assert_eq!(matched.admission(), &Admission::Admitted);
        assert_eq!(matched.declared().values().collect::<Vec<_>>(), [text]);
        grammar
    }

    #[test]
    fn the_observed_version_is_admitted_with_its_declared_version() {
        admitted("19.10", &EDRAWINGS_HSF_19_10);
    }

    #[test]
    fn the_solidworks_version_is_admitted_with_its_grammar() {
        let grammar = admitted("18.00", &EDRAWINGS_HSF_18_00);
        assert_eq!(grammar, Grammar::new(18, 0));
    }

    #[test]
    fn the_late_solidworks_version_is_admitted_with_its_grammar() {
        let grammar = admitted("19.00", &EDRAWINGS_HSF_19_00);
        assert_eq!(grammar, Grammar::new(19, 0));
    }

    #[test]
    fn version_20_90_is_admitted() {
        let grammar = admitted("20.90", &EDRAWINGS_HSF_20_90);
        assert_eq!(grammar, Grammar::new(20, 90));
    }

    #[test]
    fn another_version_or_no_version_is_residual_and_charged() {
        let other = version("21.00");
        let unknown = classify(Some(&other));
        assert_eq!(unknown.grammar(), Grammar::new(21, 0));
        let missing = classify(None);
        assert_eq!(missing.grammar(), Grammar::new(19, 10));
        for classification in [unknown, missing] {
            assert_eq!(
                classification.loss().map(|loss| loss.code),
                Some(EdrawingsLossCode::SourceDialectUnverified.kind())
            );
            let matched = classification.into_matched();
            assert_eq!(matched.dialect(), &EDRAWINGS_UNKNOWN);
            assert_eq!(matched.admission(), &Admission::Residual);
        }
    }
}
