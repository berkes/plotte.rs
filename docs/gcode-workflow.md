# G-code workflow

## Queue and preview

The sidebar workflow is **Documents**, **Machine**, **Pens & layers**,
**Process**, **Queue**, **Run**, and **Session & log**. Documents only loads
SVG files. Process creates complete G-code job files from enabled layers;
Queue owns G-code loading and entry management. Run retains the existing SVG
plotting and whole-job export until the queue plotting slice in
[#25](https://github.com/berkes/plotte.rs/issues/25).

The central preview is driven only by parsed G-code. With no entries it shows
`Open G-code to see the preview.` even when SVG documents are open. SVG-era
artwork previews and hierarchical thumbnails are not used.

### Loading and reloading

`Open G-code...` starts background loading and shows `Loading G-code...` until
the validated entries are ready. Files within one selection retain filename
order. Selections append in request order even when background work finishes
out of order. Generation controls stay locked while loading or while entries
are present. External loading and Process are mutually exclusive so generated
and external entries cannot overtake each other.

Unreadable files stay visible as Error entries and do not abort the rest of the
batch. The Queue panel shows diagnostics with their source line, or `file` for
read failures. Entries can be selected for preview, reloaded, deleted
individually, or removed with `Clear queue`.

Each entry owns a validated snapshot. An on-disk change does not alter that
snapshot until `Reload` is requested. Reload keeps the old snapshot visible
while work is pending, then replaces it with the new validated result or a
visible Error entry. Delete and Clear cancel pending work for the affected
entries, and late worker results are discarded. Clear is also available while
the first batch is still loading.

### Preview preparation

The application caches derived bounds, path segments, and path-coverage length
per entry. The central canvas and flat thumbnails use the same prepared result.
Reload, delete, clear, and relevant machine or pen-setting changes invalidate
the affected preparation. This cache does not create a second parser or a
second source of toolpath truth.

## G-code job file format

Each processed layer is a complete job containing modal setup, pen and feed
commands, parking, an in-file `M0`, drawing moves, and the footer. GRBL `$`
commands and realtime characters are not embedded. Files are named
`NNN_source_layer.gcode` with a zero-padded deterministic prefix and sanitized
source/layer components. Creation uses no-overwrite semantics: a collision
marks that layer Error, preserves the existing file, and does not stop other
layers. Successful writes are read and validated in the job worker before they
are appended in the same order.

Versioned `; plotte.rs key: value` comments record `source-svg`, `generated-utc`,
`layer-name`, optional `pen-name`, `color`, and valid optional
`drawing-width-mm`/`drawing-height-mm`. Motion and machine behavior come from
the actual G-code, not metadata. The current layer name is its color identity;
structural SVG layer names remain tracked in
[#8](https://github.com/berkes/plotte.rs/issues/8). External files may omit
metadata; malformed recognized dimensions produce a Warning and deterministic
fallback bounds without changing motion.

## Parser and coordinate contract

The temporary parser contract requires `G21` and `G90` before motion. Linear
`G1` moves also require a positive modal `F`; later moves may inherit it. `G0`
rapids do not require `F`. Feed-only `G0`/`G1` blocks update the modal feed
without creating a move. Missing setup or linear feed and zero, negative or
non-finite `F` produce Error diagnostics. Other printer-specific semantics are
being verified in [#26](https://github.com/berkes/plotte.rs/issues/26).

`G92` changes the logical work position without moving the pen. When an earlier
valid move establishes the machine position, subsequent work offsets are
applied to preview geometry, bounds and bed checks while the original logical
XYZ values remain available. If `G92` appears before a machine position is
established, the preview shows a Warning and the logical work coordinates
instead of guessing an origin; the machine bed and red bed warnings are hidden
until that origin is known. Firmware-specific reset and offset persistence
remain part of [#26](https://github.com/berkes/plotte.rs/issues/26).

With a known machine origin, preview uses raw machine millimetres: bed X is
`0..machine_width` and Y is `-machine_height..0`, with out-of-bed segments in
red. The manual **Path coverage** slider reveals parsed paths and pen up/down
markers only. It has no playback-speed or travel-time estimates; those are
deferred to [#27](https://github.com/berkes/plotte.rs/issues/27). Pen state uses
the nearest editable pen Z within 5 mm, preferring pen-up on ties; out-of-band
moves remain dark grey.
