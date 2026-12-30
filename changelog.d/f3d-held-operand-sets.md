### Changed

- Name each held pick of a Fusion operand group by its entity kind and history slot. Picks without an order sort by slot number.

### Fixed

- State the whole set that an operand group of a Fusion edge flange, hem, or surface patch selects where the input state holds it.
- Report `feature.operand-set-incomplete` where the input state does not hold every entity that an operand group selects. The members are no longer read as the whole set.
- State the body that a Fusion extrude or revolve limit names where the body has several faces.
- SolidCraft export: replace a fillet or chamfer whose edge set nothing states with a stored result. Where the design cannot be written so, write each such feature with its named edges and `writer.selection-partial`.
