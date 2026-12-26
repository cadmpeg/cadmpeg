### Changed

- Alibre: a part states degrees as its authoring angle unit where the document displays them, beside its length unit.
- Alibre: a parameter without an equation has its literal in the display unit of the document, so an angle of a quarter turn is `90[deg]`. The parameter states no unit of its own, because no record gives one. The stored value in millimetres or radians does not change.
- Alibre: the loss `alibre/history.parameter-unit-assumed` names a parameter whose unit code is not known and that is read as a length.
