# cadmpeg-lower

`cadmpeg-lower` holds the lowering steps that the cadmpeg writers share. It takes a [`cadmpeg-ir`](https://docs.rs/cadmpeg-ir) model and answers what a target format needs to know before it writes: which features and links a stored-geometry step replaces, which edge ranges and parameter-space curves the written carriers need, and which edits a retained source file can take.

It depends on no codec, and no decoder depends on it. The sealed `Encoder` contract stays in `cadmpeg-ir`.

## License

Apache-2.0.
