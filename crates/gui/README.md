# plotte-rs-gui

egui desktop GUI for the [plotte.rs](https://github.com/berkes/plotte.rs)
pen-plotter controller. Install with:

    cargo install plotte-rs-gui

Provides the `plotter-gui` binary: open SVG, connect to the plotter, process
enabled layers into complete G-code job files, read them back into the queue,
preview, and plot with pen-change pauses. G-code job creation, external loading,
and explicit reload use background workers. Preview preparation is cached per
validated entry. Job file creation uses no-overwrite writes. Pen names and
colors persist to `pens.toml` on shutdown and reload on startup without
persisting layer mappings. See the [full documentation](https://github.com/berkes/plotte.rs) for
details.
