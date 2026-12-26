### Added

- Alibre: a parameter equation of sums, products, signs, and parentheses over other parameters becomes a live expression when it gives the stored value. The loss `alibre/history.parameter-equation-assumed` names each equation that goes beyond a name, or a name divided by a number.

### Changed

- Alibre: an equation that cannot be translated keeps its text and the parameters it names, and `alibre/history.parameter-equation-unmapped` gives the reason. An equation whose result differs from the stored value is no longer stated as a live expression.
