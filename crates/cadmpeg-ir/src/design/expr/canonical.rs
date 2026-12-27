// SPDX-License-Identifier: Apache-2.0
//! Writing canonical expression text from the tokens of a source formula.

use super::super::units::UnitSymbol;
use super::{format_number, parse, ExprError, Node};

/// The canonical text of a formula that a decoder reads token by token. The
/// decoder knows the words of its source; this text and [`parse`] know the
/// signs, the precedence, and the depth of a neutral tree.
#[derive(Debug, Clone)]
pub struct CanonicalText<R> {
    text: String,
    references: Vec<R>,
    at_operand: bool,
}

impl<R> Default for CanonicalText<R> {
    fn default() -> Self {
        Self {
            text: String::new(),
            references: Vec::new(),
            at_operand: true,
        }
    }
}

impl<R: Clone> CanonicalText<R> {
    /// Adds an operator, a parenthesis, or a comma. A `+` before an operand
    /// adds nothing, because canonical text states no positive sign.
    pub fn mark(&mut self, mark: char) {
        if mark != '+' || !self.at_operand {
            self.text.push(' ');
            self.text.push(mark);
            self.at_operand = mark != ')';
        }
    }

    /// Adds a number, in `unit` where the source states one.
    ///
    /// # Errors
    ///
    /// Returns [`ExprError::Malformed`] for a number that is not finite or is
    /// negative.
    pub fn number(&mut self, value: f64, unit: Option<UnitSymbol>) -> Result<(), ExprError> {
        self.operand(&format_number(value)?);
        if let Some(unit) = unit {
            self.operand(&format!("[{}]", unit.name()));
        }
        Ok(())
    }

    /// Adds a reference.
    pub fn reference(&mut self, reference: R) {
        self.operand(&format!("${}", self.references.len()));
        self.references.push(reference);
    }

    fn operand(&mut self, text: &str) {
        self.text.push(' ');
        self.text.push_str(text);
        self.at_operand = false;
    }

    /// The tree of the text.
    ///
    /// # Errors
    ///
    /// Returns [`ExprError::Malformed`] where the tokens are not one
    /// expression, and where its tree is deeper than an expression can be.
    pub fn tree(&self) -> Result<Node<R>, ExprError> {
        parse(&self.text, &self.references, &[])
    }

    /// Like [`Self::tree`], except that a valid expression deeper than the
    /// document bound returns `Ok(None)` without recording a refused document
    /// expression.
    ///
    /// # Errors
    ///
    /// Returns [`ExprError::Malformed`] where the tokens are not one
    /// expression.
    pub fn bounded_tree(&self) -> Result<Option<Node<R>>, ExprError> {
        super::parse::parse_bounded(&self.text, &self.references, &[])
    }
}

#[cfg(test)]
mod tests {
    use super::super::{parse, Node};
    use super::{CanonicalText, UnitSymbol};

    fn read(source: &str) -> Option<Node<char>> {
        let mut text = CanonicalText::default();
        let mut tokens = source.chars().peekable();
        while let Some(token) = tokens.next() {
            match token {
                ' ' => {}
                '0'..='9' => {
                    let unit = tokens.next_if_eq(&'m').map(|_| UnitSymbol::Mm);
                    text.number(f64::from(token.to_digit(10)?), unit).ok()?;
                }
                'a'..='z' => text.reference(token),
                mark => text.mark(mark),
            }
        }
        text.tree().ok()
    }

    #[test]
    fn a_positive_sign_before_an_operand_adds_nothing() {
        for source in ["+a - +2m * (+b + 1)", "a - 2m * (b + 1)"] {
            assert_eq!(
                read(source),
                parse("$0 - 2[mm] * ($1 + 1)", &['a', 'b'], &[]).ok(),
                "{source}"
            );
        }
        assert!(read("-+-a").is_some());
    }

    #[test]
    fn tokens_that_are_not_one_expression_have_no_tree() {
        for source in [
            "", "+", "a +", "a b", "2 3", "a (b)", "(a", "a)", "* a", "()",
        ] {
            assert_eq!(read(source), None, "{source}");
        }
    }

    #[test]
    fn a_number_that_is_not_finite_is_refused() {
        assert!(CanonicalText::<char>::default()
            .number(f64::INFINITY, None)
            .is_err());
    }
}
