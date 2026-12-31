# Plotte.rs

An opinioated, desktop controller for UUNA TEK / iDraw pen plotters (DrawCore boards running GRBL 1.1).

* previews G-code with raw machine coordinates and manual path coverage.
* has workflow to plot multiple files with multiple layers.
* streams G-code over USB serial.
* saves G-code per layer.

Forked from [LordKromdar/uunatek_3_software](https://github.com/LordKromdar/uunatek_3_software).
The original python version can be found under `./python`.

## First run — calibrate before plotting

1. **Connect**: pick the COM port, click Connect. After the banner,
   the app reads the firmware settings and reports its speed limits.
   If homing is enabled in the firmware ($22=1) it homes automatically
   and sets the work origin (X0 Y0) at Home -- the carriage will move
   on connect. If homing is disabled ($22=0) it says so and uses the
   current carriage position as the origin instead (enable homing with
   `$22=1` if your machine has limit switches). The pen parks back at
   the origin before every pen change and when the plot finishes. You
   can re-zero anywhere with `Set origin here`.
2. **Check pen Z direction**: with a pen fitted, click `Pen down` then
   `Pen up`. The iDraw reference defaults are **Z0.5 = pen raised and
   Z5 = pen on paper**. If your machine moves the opposite way, swap
   the two Z values. Default drawing/travel/Z feeds are
   **2000/8000/5000 mm/min**. Existing saved configurations keep their
   saved values; adjust these settings for your machine and pen.
3. **Check orientation**: plot a small asymmetric test. If it comes
   out mirrored or rotated, toggle the `Mirror machine X/Y` boxes in
   the size panel until the plot matches the intended orientation.
   Open the generated G-code to inspect its raw machine-coordinate
   preview; mirroring is applied only to the generated G-code.
4. Do a dry run with no pen (or pen high) on a small test SVG before
   committing to a 3-hour plot.

## Processing a multi-color SVG

1. `Open SVG...` in **Documents** — loading runs in the background.
   Paths are grouped into layers by stroke color. Convert text to paths
   in Inkscape first (*Path → Object to Path*).
2. Check the bed, feeds, pen positions, and parking in **Machine**.
3. Enable layers and optionally bind pens in **Pens & layers**.
4. Choose **Process → Process all...** and select an output directory.
   Enabled layers are written in the background in pen, document, and
   layer-color order. Each row reports Unprocessed, Processing,
   Processed, Warning, or Error.
5. Review the generated entries in **Queue** and the canonical preview.
   Every file is read and validated in the job worker before it is
   appended; generation controls stay locked until the queue is cleared.

The current **Run** panel still plots the SVG path and retains its
controls until queue plotting lands in
[#25](https://github.com/berkes/plotte.rs/issues/25). `Save G-code...`
still exports the existing whole job, with `M0` pauses between colors,
for UGS, CNCjs, or another sender; per-layer processing does not replace
it.

## Pen library persistence

Pen names and colors are saved to `pens.toml` when the app exits and loaded on
the next start. Adding, renaming, recoloring, and removing pens therefore
survives a restart; layer-to-pen mappings are not persisted. A missing file
starts with an empty library. A malformed or unreadable file is reported and is
not overwritten on shutdown.

The separate pen library uses the standard per-user config directory while
settings discovery remains unchanged until #20:

- Linux: `$XDG_CONFIG_HOME/plotte.rs/pens.toml`, or
  `~/.config/plotte.rs/pens.toml` when `XDG_CONFIG_HOME` is unset.
- macOS: `~/Library/Application Support/plotte.rs/pens.toml`.
- Windows: `%APPDATA%\plotte.rs\pens.toml`.

## G-code workflow

See [G-code workflow](docs/gcode-workflow.md) for background loading, validated
queue snapshots, cached previews, the job file format, and the temporary parser
contract.

## Logging

At startup the GUI writes a live log to a new file named with its UTC
start timestamp, including microseconds (for example
`plot-20261228-121755.123456.log`). Log entries also have RFC 3339 UTC
timestamps.

Default directories:

- Linux: `$XDG_STATE_HOME/plotte.rs/logs`, or
  `~/.local/state/plotte.rs/logs` when `XDG_STATE_HOME` is unset.
- macOS: `~/Library/Logs/plotte.rs`.
- Windows: `%LOCALAPPDATA%\plotte.rs\logs`.

Logging is enabled by default. These options are available only in the
settings TOML, not in the UI:

```toml
logging_enabled = true
# log_dir = "/absolute/path/to/logs"
```

`log_dir` overrides the default directory. Changes apply at the next
startup, and saving settings from the UI preserves both options.

## Speed

Streaming uses GRBL's character-counting protocol (the controller's
receive buffer is kept full rather than waiting for an `ok` per line),
so the motion planner always has lookahead and can sustain high feeds
through short segments. On connect the app also reads the firmware
settings and reports the machine's own caps: `$110/$111` clamp the
maximum feed rate, and `$120/$121` (acceleration) decide how quickly
it can reach it -- if plots still feel slow, those settings on the
board are the remaining limit, not the sender. GRBL also slows down
through tight corners by design (junction deviation, `$11`).

## Tuning

- **Draw feed**: defaults to 2,000 mm/min; the boards are rated to
  12,000. Fine nibs like slower speeds.
- **Curve quality**: the selector in the size panel sets the maximum
  deviation of straight segments from the true curve (Draft 0.5 mm to
  Ultra fine 0.02 mm; default Fine 0.05 mm). Flattening is
  curvature-aware, so tight little circles get the points they need
  while gentle sweeps stay economical. Changing quality re-flattens
  the loaded SVG in the background, keeping your size, offsets, and
  layer selections. Finer quality = smoother curves but more G-code
  and slightly slower plots; path simplification scales with the
  chosen quality automatically.
- **Acceleration is usually the real speed limit**: at $120/$121=300
  mm/s^2 the machine needs ~67 mm just to ramp up to 12,000 mm/min, so
  short strokes never reach top speed no matter what F says. Check
  your values by typing `$$` into the manual command box; raise with
  e.g. `$120=800` and `$121=800` (the vendor software typically runs
  higher acceleration than GRBL defaults). Change gradually and watch
  for skipped steps or excessive vibration.
- **Travel moves** use `G0` rapids; set `use_rapids=False` in
  `gcode_gen.PlotSettings` if you prefer capped-speed travel.
