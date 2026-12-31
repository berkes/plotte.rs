# plotte-rs-svg2gcode

SVG → flattened polylines → G-code conversion for the
[plotte.rs](https://github.com/berkes/plotte.rs) pen-plotter controller.

Pure computation, no I/O. In addition to layer emission, it assembles complete
G-code jobs for individual layers with versioned comment metadata and
deterministic sanitized filenames. Filesystem creation and parser readback
live in the GUI workflow. See the
[full documentation](https://github.com/berkes/plotte.rs) for details.
