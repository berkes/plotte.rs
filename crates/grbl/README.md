# plotte-rs-grbl

GRBL 1.1 serial connection actor for the
[plotte.rs](https://github.com/berkes/plotte.rs) pen-plotter controller.

Handles streaming with character-counting flow control, realtime
commands (hold/resume/status/soft-reset), status parsing, and abort
recovery. See the [full documentation](https://github.com/berkes/plotte.rs)
for details.

## Standalone G-code parsing

`grbl::gcode::parse` currently accepts `G21`/`G90` setup, linear `G0`/`G1`
moves with `X`/`Y`/`Z`/`F`, and `M0` pauses. Motion requires both setup
commands and a positive modal feed rate. Later moves inherit the feed;
missing feed and zero, negative or non-finite `F` produce Error diagnostics.
This strict temporary contract is tracked in
[#26](https://github.com/berkes/plotte.rs/issues/26). Unsupported commands
and malformed input produce located Error diagnostics. Coordinates remain
raw machine millimetres; bed warnings use
X `0..width` and Y `-height..0` without applying a safety margin.

Versioned metadata uses semicolon-comment key:value pairs:

```gcode
; plotte.rs version: 1
; plotte.rs drawing-width-mm: 210
; plotte.rs drawing-height-mm: 297
```

The dimensions are optional but must be provided together. A valid pair
overrides the derived bounding-box size at its derived machine-space
top-left. Invalid, incomplete, or unversioned dimensions produce a Warning
and fall back to derived bounds. Other `plotte.rs` keys are retained in
`metadata.values` for subsequent workflow slices.
