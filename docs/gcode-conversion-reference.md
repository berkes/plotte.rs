# G-code Conversion Reference — Inkscape iDraw extensions

This document is extracted from the Python code in `/home/ber/.config/inkscape/extensions/` (the AxiDraw /
iDraw Inkscape extension suite that drives the uunatek plotters). It records how SVG
is converted into plotter commands ("gcode"), the exact wire protocol used, and all
default settings. It is intended as documentation for `plotte.rs` and as a reference
for future gcode parsing, sending and semantics.

Two protocol families exist in this tree:

| Family | Extensions | Low-level driver | Wire protocol |
|---|---|---|---|
| AxiDraw (EBB firmware) | `axidraw*.inx/.py` | `axidraw_deps/plotink/` (`ebb_serial.py`, `ebb_motion.py`) | EBB ASCII command set (`SM`, `EM`, `SP`, `SC`, …), terminated by `\r` |
| iDraw / uunatek (DrawCore firmware) | `idraw*.inx/.py` | `idraw_deps/drawcore_plotink/` (`drawcore_serial.py`, `drawcore_motion.py`) | Grbl-style G-code (`G1`, `G4`, `$H`, `$SLP`, …), terminated by `\r`, replies `ok` |

Both share the same SVG-digestion, optimization and trajectory-planning code; only the
final command emission differs.

---

## 1. Pipeline overview

```
SVG document
  │  digest_svg.py  (DigestSVG.process_svg / traverse / digest_path)
  ▼
DocDigest  (path_objects.py: layers → PathItem → subpaths = vertex lists in INCHES)
  │  boundsclip.py / clipping.py (hidden-line removal, bounds clipping)
  │  plot_optimizations.py (join ends, supersample, randomize, reorder)
  ▼
flattened digest (one polyline per PathItem)
  │  axidraw.py plot_doc_digest → plot_polyline (per layer, per path)
  ▼
motion.py  trajectory() / plan_trajectory() / compute_segment()
  │  builds move_list: ['lower'|'raise'|'SM', params, seg_data]
  ▼
dripfeed.py  feed() / feed_sm()
  │  emits one wire command per move
  ▼
plotink.ebb_motion / drawcore_plotink.drawcore_motion  →  serial port
```

Key entry classes: `axidrawinternal.axidraw.AxiDraw` (axidraw_deps) and
`idraw2_0internal.idraw.iDraw` (idraw_deps). The Inkscape `.inx` files call thin
wrappers (e.g. `axidraw_control.py`, `idraw2_0_control.py`) which load a sibling
`*_conf.py` module as `params`.

---

## 2. Units and coordinate system

* All internal geometry is in **inches** (`doc_units = "in"` in `axidraw.py effect()`).
* SVG user units are CSS pixels: `PX_PER_INCH = 96.0` (`plotink/plot_utils.py:54`).
  `getLengthInches()` converts document width/height to inches; `unitsToUserUnits()`
  converts mm/cm/in/pc/pt/px. A missing `viewBox` is treated as `scale(1/96)`.
* The viewBox produces an initial transform
  `scale(s_x,s_y) translate(o_x,o_y)` from `plot_utils.vb_scale(...)`.
* Plotter native motor axes are **not** X and Y but the diagonals
  (`motion.py compute_segment`):
  ```python
  motor_dist1 = delta_x_inches + delta_y_inches   # Motor 1 ("A")
  motor_dist2 = delta_x_inches - delta_y_inches   # Motor 2 ("B")
  motor_steps1 = int(round(ad_ref.step_scale * motor_dist1))
  motor_steps2 = int(round(ad_ref.step_scale * motor_dist2))
  ```
* `step_scale` converts inches → motor steps on the native axes:
  `step_scale = native_res_factor` (low-res, 8X microstepping) or
  `2.0 * native_res_factor` (high-res, 16X microstepping).
  * AxiDraw: `native_res_factor = 1016.0` → ≈1437 / ≈2874 steps per inch on native axes.
  * iDraw:   `native_res_factor = 1270.0`.
* Physical travel bounds (inches, `self.bounds = [[0,0],[x_max,y_max]]`, slightly
  inflated by 1e-9) come from the model; see §7.3. All motion is clamped to these
  (`plot_utils.checkLimitsTol`, tolerance `bounds_tolerance = 0.003` in).
* After plotting, the carriage returns to the "home"/parking position
  `start_pos_x = 0`, `start_pos_y = 0` (inches).

---

## 3. SVG → path digestion (`digest_svg.py`, `path_objects.py`)

### 3.1 Elements handled
`DigestSVG.traverse()` recursively walks the document and converts:

* `path` — parsed via `simplepath.parsePath` → `cubicsuperpath.CubicSuperPath`, then
  each cubic subpath is flattened to straight segments by
  `plot_utils.subdivideCubicPath(subpath, bezier_tolerance)` with
  `curve_tolerance = 0.002` in (0.05 mm) by default.
* `rect` (incl. rounded corners via `A` arcs), `line`, `polyline`, `polygon` (polygon
  gets a closing `Z`), `circle`/`ellipse` (two 180° arcs) — all converted to path data.
* `g` with `inkscape:groupmode="layer"` becomes a **layer**; other `g`, `a`, `switch`,
  `symbol` (only inside `use`), and `use` (xlink:href resolved, x/y applied as translate)
  are traversed with composed transforms (`simpletransform.composeTransform`).
* Ignored: `defs`, `metadata`, `namedview`, gradients, `style`, `pattern`, `title`,
  `desc`, `font`, `color-profile`, `foreignObject`, comments, etc.
* `text`/`flowRoot` and `image` are **not** plotted — a warning is recorded.
* `display:none` (style or attribute) skips the node and its children; `visibility:hidden`
  skips the node but visible children may still plot.

### 3.2 Styles
Only `fill`, `stroke`, `fill-rule`, `visibility`, `display` are tracked
(`inherit_style()`); style attribute beats presentation attribute beats parent.
Fill is dropped from paths that have only 2-vertex subpaths. With hidden-line removal
(`hiding=True`), `clipping.py` uses fills/clip paths and finally
`remove_unstroked()` keeps only stroked paths; without hiding, paths are clipped at the
plot bounds by `boundsclip.clip_at_bounds()` (splitting subpaths at the boundary).

### 3.3 Layers and layer-name control syntax
Each Inkscape layer name is parsed by `LayerProperties.parse()`
(`path_objects.py`), syntax per https://wiki.evilmadscientist.com/AxiDraw_Layer_Control:

```
%...            documentation layer, never plotted
!<rest>         pause the plot at the start of this layer
<number><rest>  layer number (used by "layers" mode to select one layer, 0–1000)
+d<ms>          delay in milliseconds at the start of the layer
+h<0-100>       temporary pen-down height (%) for this layer
+s<1-110>       pen-down speed override for this layer
<anything else> free text
```
Example: `!2+h80+s50 notes` = layer 2, pause first, pen height 80, speed 50.
At plot time `eval_layer_props()` applies pause (`plot_status.stopped = -1` +
`pause_check()`), delay (`dripfeed.page_layer_delay`), temp height
(`pen.set_temp_height`) and speed (`use_layer_speed` → re-`enable_motors()`).

### 3.4 The "Plob" (Plot Object) intermediate format
The digest can be serialized to a restricted SVG subset called a **Plob**
(`PLOB_VERSION = "1"`, `path_objects.py`): root `<svg>` contains only `<g>` layers with
`inkscape:groupmode="layer"` and `inkscape:label` = composed layer name, each
containing only `<polyline points="x,y x,y ...">` elements (coordinates in inches,
6-digit fixed precision). A `<plotdata>` element stores resume state (see §8).
`verify_plob()` checks model + `plob_version` and rejects transforms; a valid plob
skips all pre-processing.

### 3.5 Optimizations (`plot_optimizations.py`)
Applied in `prepare_document()` / `randomize_optimize()` unless a valid plob was found:

1. `connect_nearby_ends(digest, allow_reverse, min_gap)` — joins path ends closer than
   `min_gap` (AxiDraw 0.006 in, iDraw 0.008 in) into single polylines, replacing the
   pen-up hop by pen-down travel; reversal allowed when `reordering in [2,3]`.
   Disabled when `reordering == 4` or `min_gap < 0`.
2. `supersample(digest, segment_supersample_tolerance)` — removes redundant vertices.
   Tolerance = `curve_tolerance/10` (AxiDraw); iDraw: `bezier_segmentation_tolerance/16`
   with `bezier_segmentation_tolerance = 0.02/smoothness`, `smoothness = 10.0`.
3. `randomize_start(digest, seed)` — if `random_start`, rotates vertex order of closed
   paths to hide the pen-down artifact.
4. `reorder(digest, allow_reverse)` — if `reordering in [1,2,3]`: nearest-neighbor
   path sorting per layer (spatial grid), optionally reversing paths (`reordering 2`).

---

## 4. Motion planning → move list (`motion.py`)

For each polyline (`plot_polyline`): raise pen → pen-up move to first vertex
(`go_to_position`) → `motion.trajectory()` → `dripfeed.feed()` → raise pen.

`trajectory()` returns `move_list = [['lower',None], ['SM', (steps2, steps1, ms), seg_data]…, ['raise',None]]`.

`plan_trajectory()` implements look-ahead trapezoidal velocity planning:

* Speeds in in/s: `speed_pendown` / `speed_penup` (scaled, see §7); accel =
  `accel_rate` (40 in/s² pen-down) or `accel_rate_pu` (60 in/s² pen-up) × `accel/100`.
* Segments shorter than one step (`max_step_dist_lr = 0.000696` / `max_step_dist_hr =
  0.000348` in) are dropped.
* Per-vertex velocity limits from acceleration, cornering
  (`delta = cornering/5000`, cornering default 10.0; junction limit
  `v = sqrt(accel * delta*sin(θ/2)/(1-sin(θ/2)))` via dot product), then a backward
  pass clamps velocities so the path can decelerate to the final vertex (v=0).
* `compute_segment()` converts each segment to constant-velocity slices of
  `time_slice = 0.025` s (25 ms), choosing among 4 cases: trapezoid (accel–cruise–
  decel), triangle, linear ramp, or constant velocity (`const_speed` option forces
  constant pen-down velocity; factors `const_speed_factor_lr = 0.25`,
  `const_speed_factor_hr = 0.4`). AxiDraw only: segments < 0.2 in get speed×0.6 and
  accel×0.8 (removed in the iDraw variant).
* Final scaling maps fractional distances onto integer motor steps; moves are emitted as
  `['SM', (move_steps2, move_steps1, move_time_ms), seg_data]` with `move_time ≥ 1` ms
  and per-axis rate clamped below `max_step_rate = 24.995` steps/ms (25 kHz EBB limit)
  by incrementing the duration.

---

## 5. Wire protocol A — AxiDraw / EBB (`plotink/ebb_serial.py`, `ebb_motion.py`)

### 5.1 Serial transport
* Device found by USB description starting `EiBotBoard` or VID:PID `04D8:FD92`.
* `serial.Serial(port, timeout=1.0)`; handshake: send `v\r`, expect a line starting
  `EBB` (firmware version string, e.g. `EBB Firmware Version 2.x.x` via query `V\r`).
* **Every command/query ends with `\r` (CR)**. Commands expect a reply line starting
  `OK`; queries return a data line followed by an extra `OK`/blank line (skipped for
  `A, I, MR, PI, QM, QG, V`).

### 5.2 Command set actually used by this extension

| Command | Meaning | Emitted by |
|---|---|---|
| `SM,<duration_ms>,<steps1>,<steps2>\r` | Timed stepper move, native axes (motor1 = X+Y, motor2 = X−Y). `SM,<ms>,0,0` = timed pause (max 750 ms per command) | `ebb_motion.doXYMove` (via `dripfeed.feed_sm`), `doTimedPause` |
| `XM,<ms>,<A>,<B>\r` | Move A/B axes (A+B, A−B) | `doABMove` |
| `LM,<rate1>,<steps1>,<accel1>,<rate2>,<steps2>,<accel2>[,clear]\r` | Low-level move (fw ≥ 2.7.0) | `doLowLevelMove` |
| `HM,<rate>[,<pos1>,<pos2>]\r` | Absolute move / return to motor-enable position (fw ≥ 2.6.2/2.7.0) | `doAbsMove` |
| `EM,<res>,<res>\r` | Enable motors; res 0=off, 1=16X, 2=8X, 3=4X, 4=2X, 5=full-step microstepping | `sendEnableMotors` (`enable_motors()`: res 1 high-res default, 2 low-res) |
| `EM,0,0\r` | Disable motors (align mode, `disable_xy`) | `sendDisableMotors` |
| `SP,1,<ms>[,<pin>]\r` | Pen up (servo), duration ms; `SP,0,<ms>[,<pin>]` = pen down. Pin default `servo_pin = 1` | `sendPenUp` / `sendPenDown` (`pen_handling.py`) |
| `SC,4,<v>\r` / `SC,5,<v>\r` | Set pen-up / pen-down servo position (1–65535, units of 83.3 ns; from `servo_min/max` + %: `servo_min + (servo_max-servo_min)*pos/100`) | `setPenUpPos` / `setPenDownPos` |
| `SC,11,<v>\r` / `SC,12,<v>\r` | Pen-up / pen-down rate | `setPenUpRate` / `setPenDownRate` |
| `SC,8,8\r` / `SC,8,1\r` | Servo PWM channels: 8 (standard) or 1 (narrow-band servo, `penlift=3`) | `pen_handling.servo_init` |
| `SR,<timeout_ms>[,<state>]\r` | Servo power auto-off after last motion (fw ≥ 2.6.0); default `servo_timeout = 60000` ms | `servo_timeout` |
| `SL,<v>\r` / `QL\r` | Set/query EBB "layer" variable (stores layer code `1+pen_pos_up//2`, or `71+…` for narrow-band, to detect pen-state config) | `setEBBLV` / `queryEBBLV` |
| `QP\r` | Query pen up (0 = down) | `QueryPenUp` |
| `QB\r` | Query pause button | `QueryPRGButton` |
| `QS\r` | Query step positions `a,b` | `query_steps` (walk_home) |
| `QC\r` | Query input voltage (2nd value < 250 ⇒ warning, ~300 = 9 V) | `queryVoltage` |
| `QG\r` | Query status bitmask (bit 32 = button, low nibble = busy) | `serial_utils.exhaust_queue` |
| `PI,<port>,<pin>\r` | Read I/O pin (used to detect motor enable/microstep state) | `query_enable_motors` |
| `PO,B,<pin>,<state>\r` + `PD,B,<pin>,0\r` | Configure/set port-B output pin (B3 used as pen-down indicator / laser when `use_b3_out`) | `PBOutConfig` / `PBOutValue` |
| `TP\r` | Toggle pen | `TogglePen` |
| `V\r` | Query firmware version string | `queryVersion` |
| `QT\r` / `ST,<name>\r` / `RB\r` | Query/write nickname (fw ≥ 2.5.5), reboot | naming, manual commands |
| `BL\r` | Enter bootloader | `bootload` |

Pen-lift timing sent with `SP`: computed in `PenLiftTiming.update()` as a 4th-power
blend of a fast sweep `servo_move_slope*v_dist + servo_move_min` and a slow sweep
`servo_sweep_time*v_dist/pen_rate`, plus `pen_delay_up/down`:

```python
v_time = int(((servo_move_slope*v_dist + servo_move_min)**4 +
              (servo_sweep_time*v_dist / pen_rate)**4) ** 0.25)
```

Standard servo params: `servo_max = 27831`, `servo_min = 9855` (83.3 ns units,
≈2.32 ms / ≈0.82 ms), `servo_sweep_time = 200` ms, `servo_move_min = 45` ms,
`servo_move_slope = 2.69` ms/%. Narrow-band (`penlift=3`, pin 2):
`nb_servo_max = 12600`, `nb_servo_min = 5400`, `nb_servo_sweep_time = 70` ms,
`nb_servo_move_min = 20`, `nb_servo_move_slope = 1.28`.

---

## 6. Wire protocol B — iDraw / uunatek DrawCore (`drawcore_plotink/`)

This is the protocol spoken by the uunatek plotters. It is **Grbl-flavored G-code**,
not EBB commands.

### 6.1 Serial transport (`drawcore_serial.py`)
* Device found by VID:PID `1A86:7523` (CH340) or `1A86:8040` (CH341).
* `serial.Serial()` with **baudrate = 115200, timeout = 1 s, rts = False, dtr = False**.
* Handshake: send `$B\r` (read 2 lines), then `v\r`; expect a line starting `DrawCore`
  (e.g. `DrawCore V2.x`). Firmware compared via `min_version` against `DrawCore V<x.y>`.
* All commands end with `\r`; replies start with `ok`. `query_all()` sends a command,
  sleeps 1 s, and reads all (`$$` settings dump, `$RST=*` factory reset).

### 6.2 G-code dialect emitted

| Command | Meaning | Emitted by |
|---|---|---|
| `G1G91X{x}Y{y}\r` | **Relative XY move** (G91). One per planned motion slice. `x = (steps2−steps1)/200`, `y = −(steps1+steps2)/200`, where steps1/steps2 are the native-axis motor steps from `compute_segment` and the `/100` inside `doXYMove` (plus `/2`) yields these. Units as sent: steps/100 | `drawcore_motion.doXYMove` ← `dripfeed.feed_sm` for every `SM` move. Note: the planned duration is **not** sent; speed comes from the current F feedrate |
| `G1G91X{x}Y{y}F{f}\r` | Relative XY move with feedrate | `doMove` (manual `machine_origin` walk) |
| `G1 F{f}\r` | Set feedrate only. f = `speed_penup` before pen-up travel / walks; f = `speed_pendown` after pen-down | `idraw.py` walk (line ~589), `sendPenUp/Down` |
| `G1G90 Z{z}F{f}\r` | **Absolute Z move** = pen up/down. `z = pen_pos_up` (default 0.5) or `pen_pos_down` (default 5.0), in **mm**; `f = pen_rate_raise`/`pen_rate_lower` (default 5000, mm/min) | `sendPenUp` / `sendPenDown` (`pen_handling.py`) |
| `G4 P{s}\r` | Dwell seconds (0.5 s used in pen cycle / laser cycle) | `pen_handling.cycle`, laser cycle |
| `G1 F{f} M3 S{s}\r` | Spindle/laser on: `M3 S<power*10>` (laser_power 0–100 % → S 0–1000). `S0` = off | `PBOutValue` (laser modes, `use_pwm_out`) |
| `$SLP\r` | Motors to sleep / disable (align mode, `disable_xy`, after machine_origin) | `sendDisableMotors` |
| `$H\r` | Homing cycle (manual `machine_origin`) | `GoHome` |
| `$1=255\r` / `$1=254\r` | Grbl setting: lock / unlock motors (`lock_motor` / `unlock_motor`) | manual commands |
| `$QP\r` | Query pen state | `QueryPenUp` |
| `$B\r` | Query button | `QueryPRGButton` |
| `$QT\r` / `$ST=<name>\r` | Query / write nickname (fw ≥ 2.13, name uppercased, ≤16 chars) | naming |
| `V\r` | Version string | `queryVersion` |
| `$$\r`, `$RST=*\r` | Dump / reset all settings (manual `list_drawcore_info`, `default_settings`) | `query_all` |
| `$TP{u},{d}\r` | Set pen up/down positions | `TogglePen` |

Motor enable in the iDraw variant is a no-op (`sendEnableMotors` body commented out);
resolution (`resolution` 1/2) only changes `step_scale` (2×1270 vs 1270) and the
speed scaling. `query_enable_motors` returns `(None, None)`.

### 6.3 Speed mapping (iDraw)
`speed_pendown`/`speed_penup` are **mm/min feedrates** (GUI: "Writing/Drawing speed
(mm/min)", default 2000 / 8000; constrained to 1–15000). They are used directly as the
grbl `F` value. Internally `self.speed_pendown = speed_pendown * speed_lim_xy_hr/110`
with `speed_lim_xy_hr = speed_lim_xy_lr = 110` for iDraw (so effectively unchanged) —
this differs from AxiDraw where the limits are 8.6979 / 15.0 in/s.

### 6.4 Axis sign convention (iDraw)
Manual walks call `go_to_position(-f_y, -f_x, ...)` — the DrawCore X/Y axes are swapped
and negated relative to the internal SVG coordinate system. In `doXYMove` the emitted
`X`/`Y` are derived as shown above (swapped, negated, ÷100).

---

## 7. Default settings

### 7.1 AxiDraw (`axidraw_deps/axidrawinternal/axidraw_conf.py`, identical to top-level `axidraw_conf.py` plus ArtStation travel sizes)

User-adjustable (also in GUI `axidraw.inx`):

| Setting | Default | Range/notes |
|---|---|---|
| mode | `plot` | plot, layers, setup(align/toggle/cycle), manual, resume, sysinfo, version, options |
| speed_pendown | 25 | 1–110 (%); × `speed_lim_xy_hr/110` → in/s |
| speed_penup | 75 | 1–200 (%); pen-up in/s |
| accel | 75 | 1–110 % of accel_rate |
| pen_pos_up | 60 | 0–100 % servo |
| pen_pos_down | 30 | 0–100 % |
| pen_rate_raise | 75 | 1–200 |
| pen_rate_lower | 50 | 1–200 |
| pen_delay_up / pen_delay_down | 0 / 0 | ms |
| const_speed | False | constant pen-down speed |
| report_time | False | print elapsed time |
| default_layer | 1 | layers mode 1–1000 |
| manual_cmd | `fw_version` | see §5.2 |
| dist | 1.0 | walk distance (in, or mm for walk_mm*) |
| copies | 1 | 0 = continuous |
| page_delay | 15 | s between copies |
| preview | False | simulate only |
| rendering | 3 | 0 none, 1 pen-down, 2 pen-up, 3 all |
| model | 1 | 1=V2/V3/SE-A4, 2=V3/A3, 3=V3XLX, 4=MiniKit, 5=SE/A1, 6=SE/A2, 7=V3/B6, 1824/2436=ArtStation |
| penlift | 1 | 1 default, 2 standard servo, 3 narrow-band |
| port | None | first unit found |
| port_config | 0 | 0 first found, 1 first AxiDraw, 2 named only, 3 all units |
| auto_rotate | True | rotate portrait pages; `auto_rotate_ccw = True` |
| reordering | 0 | 0 least, 1 basic reorder, 2 +reversal, 3 deprecated, 4 strict file order |
| random_start | False | |
| hiding | False | hidden-line removal |
| webhook / webhook_url | False / None | POST after plot |
| digest | 0 | 0 off, 1 save plob, 2 digest only |
| resolution | 1 | 1 high-res 16X (~2874 steps/in native), 2 low-res 8X (~1437) |

Config-only (`axidraw_conf.py`):
`servo_timeout=60000` ms, `check_updates=True`, `use_b3_out=False`,
`report_lifts=False`, `auto_clip_lift=True`, `preview_color_up='LightPink'`,
`preview_color_down='Blue'`, `skip_voltage_check=False`, `clip_to_page=True`,
`min_gap=0.006` in, `servo_pin=1`, servo params as in §5.2,
`native_res_factor=1016.0`, `max_step_rate=24.995` steps/ms,
`speed_lim_xy_lr=15.000` in/s, `speed_lim_xy_hr=8.6979` in/s,
`max_step_dist_lr=0.000696` in, `max_step_dist_hr=0.000348` in,
`const_speed_factor_lr=0.25`, `const_speed_factor_hr=0.4`,
`start_pos_x=0`, `start_pos_y=0`, `accel_rate=40.0` in/s², `accel_rate_pu=60.0` in/s²,
`time_slice=0.025` s, `button_interval=0.05` s, `bounds_tolerance=0.003` in,
`cornering=10.0`, `curve_tolerance=0.002` in, `segment_supersample_tolerance=curve_tolerance/10`.

### 7.2 iDraw / uunatek (`idraw2_0_conf.py`, identical inside `idraw_deps/idraw2_0internal/`; GUI in `idraw2_0.inx`, laser variant `idraw2_0_laser.inx`)

| Setting | Default | Range/notes |
|---|---|---|
| mode | `plot` | + `laser_on`, `laser_off`, `laser_focus`, `cycle_laser` |
| speed_pendown | **2000** | mm/min, 1–15000 (GUI max 25000); used as grbl `F` |
| speed_penup | **8000** | mm/min |
| accel | 75 | 1–110 |
| pen_pos_up | **0.5** | **mm** (Z), 0–10 (GUI 0.1–7.0) |
| pen_pos_down | **5.0** | mm (Z), 0–10 (GUI 0.1–10.0) |
| laser_power | 50.0 | 0–100 %, sent as `M3 S<power*10>` |
| laser_focus_power | 3.0 | 0–100 % |
| pen_rate_raise | 5000 | mm/min Z feed, 1–15000 (GUI options 1000/2500/5000/10000) |
| pen_rate_lower | 5000 | mm/min |
| pen_delay_up/down | 0 | ms (GUI 0–500; unused by DrawCore pen path) |
| copies / page_delay | 1 / 15 s | |
| model | 1 | 1–4 iDraw + 5=SE/A1, 6=SE/A2, 7=V3/B6, 8=SE/A0 |
| reordering | 0 | 0 preserve, 1 reorder, 2 + reversal |
| resolution | 1 | only changes step_scale (1270 vs 2540) |
| min_gap | **0.008** in | path joining threshold |
| use_pwm_out | 0 | 0 pen only, 1 PWM/laser only, 2 both |

Config-only differences vs AxiDraw: `native_res_factor = 1270.0`,
`speed_lim_xy_lr = speed_lim_xy_hr = 110`, `y_travel_default = 8.27` in (210 mm;
AxiDraw 8.58 in/218 mm), extra `x/y_travel_SEA0 = 46.85/33.11` in,
`smoothness = 10.0`, `bezier_segmentation_tolerance = 0.02/smoothness`,
`segment_supersample_tolerance = bezier_segmentation_tolerance/16`, `curve_tolerance = 0.002`,
servo limits `servo_max = 27831`, `servo_min = 9855`, `servo_pin = 1`,
`const_speed_factor_*` commented out, `accel_rate = 40.0`, `accel_rate_pu = 60.0`,
`time_slice = 0.025`, `bounds_tolerance = 0.003`, `cornering = 10.0`,
`button_interval = 0.05`, `start_pos = (0,0)`.

### 7.3 Travel bounds per model (inches, X × Y)

| model | AxiDraw | iDraw |
|---|---|---|
| default (V2/V3/SE-A4) | 11.81 × 8.58 (300×218 mm) | 11.81 × 8.27 (300×210 mm) |
| 2 (V3/A3, SE/A3) | 16.93 × 11.69 | same |
| 3 (V3 XLX) | 23.42 × 8.58 | same |
| 4 (MiniKit) | 6.30 × 4.00 | same |
| 5 (SE/A1) | 34.02 × 23.39 | same |
| 6 (SE/A2) | 23.39 × 17.01 | same |
| 7 (V3/B6) | 7.48 × 5.51 | same |
| 8 | — | 46.85 × 33.11 (SE/A0) |
| 1824 / 2436 (ArtStation) | 24 × 18 / 36 × 24 | — |

Bounds are enforced as `[0,0]`–`[x_max,y_max]` with 1e-9 slack; vertices are truncated to
bounds in `plot_polyline`, and `compute_segment` warns beyond `bounds_tolerance`.

---

## 8. In-SVG metadata (resume / plob)

Plot state is stored in a `<plotdata>` element in the SVG
(`plot_status.py read_from_svg/write_to_svg`):

| attribute | units | meaning |
|---|---|---|
| `application` | — | software name |
| `model` | — | plotter model number |
| `plob_version` | — | plob format version ("1") |
| `layer` | — | layer being plotted (−1 = all) |
| `pause_dist`, `pause_ref` | µm (inch×25400) | pen-down distance at pause |
| `last_x`, `last_y` | mm | carriage position at pause |
| `rand_seed` | — | randomization seed |
| `row` | — | progress row |

`manual` commands `res_read`, `res_adj_in`, `res_adj_mm` read/adjust `pause_dist`;
`strip_data` removes `WCB`, `MergeData`, `plotdata`, `eggbot` nodes. Resume mode
(`res_plot`) crops the digest to `pause_dist` (`DocDigest.crop`) and continues;
`res_home` returns to `last_x,last_y` then home.

---

## 9. Source file map

```
/home/ber/.config/inkscape/res/extensions/
├── axidraw.inx, axidraw_control.py, axidraw_conf.py      # AxiDraw GUI entry + defaults
├── idraw2_0.inx, idraw2_0_control.py, idraw2_0_conf.py  # iDraw GUI entry + defaults (uunatek)
├── idraw2_0_laser.inx, idraw1_0*.inx, idraw_HSE.inx ...  # variants (laser, older models)
├── axidraw_deps/
│   ├── axidrawinternal/        # AxiDraw logic: axidraw.py, digest_svg.py, path_objects.py,
│   │                           # motion.py, dripfeed.py, pen_handling.py, plot_optimizations.py,
│   │                           # boundsclip.py, clipping.py, plot_status.py, serial_utils.py,
│   │                           # axidraw_options/{common_options,versions}.py, axidraw_conf.py
│   └── plotink/                # EBB protocol: ebb_serial.py, ebb_motion.py, ebb_calc.py, plot_utils.py
└── idraw_deps/
    ├── idraw2_0internal/       # same structure as axidrawinternal, iDraw flavor (idraw.py, motion.py, …)
    └── drawcore_plotink/       # DrawCore protocol: drawcore_serial.py, drawcore_motion.py, plot_utils.py
```

Software versions found in the tree: extension core `axidrawinternal 3.9.5`
(2023-12-06), `plotink ebb_motion 0.26` / `ebb_serial 0.19`, DrawCore driver
`drawcore_motion 2.20` / `drawcore_serial 2.20` (2025-06-29).
