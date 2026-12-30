# plotte-rs-gui

egui desktop GUI for the [plotte.rs](https://github.com/berkes/plotte.rs)
pen-plotter controller. Install with:

    cargo install plotte-rs-gui

Provides the `plotter-gui` binary: open SVG, connect to the plotter,
preview, and plot with pen-change pauses. Pen names and colors persist to
`pens.toml` on shutdown and reload on startup without persisting layer
mappings. See the [full documentation](https://github.com/berkes/plotte.rs) for
details.
