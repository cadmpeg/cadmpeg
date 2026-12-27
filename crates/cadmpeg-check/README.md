# cadmpeg-check

`cadmpeg-check` validates [`cadmpeg-ir`](https://docs.rs/cadmpeg-ir) models. `validate_neutral` runs the part 10 rules on a whole document, and the admission routes of `validate::admit` run named subsets of them on candidate or in-progress IR. It also holds `ModelDraft`, in which decoders build a model and admit it, and `Editor`, an editing session that refuses each design edit whose result holds an Error finding the document did not hold.

It depends on no codec. The data model, the operations that change it, the sealed `Encoder` contract, and the decode wrapper stay in `cadmpeg-ir`.

## License

Apache-2.0.
