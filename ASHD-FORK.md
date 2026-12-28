# ashd fork of niri

This branch (`ashd`) is a fork of upstream niri (base: `73a04441`, v26.04+). It adds a
per-workspace **infinite canvas** window mode next to niri's scrolling strip. Everything else
behaves exactly like upstream: with the default config, and on any workspace that never enters
canvas mode, layout and rendering go through the same code paths with bit-identical numbers.
The exceptions are in and around niri's overview (see "Overview"): its zoom fits the workspaces, the row
of workspaces stops at its ends, neighbours part under a dragged window and move to their new places
when workspaces come and go, the focus ring is wider and only on one window, and the backdrop has its
colour only there. The touchpad and touchscreen gestures changed too: a vertical four-finger swipe
follows the fingers (see "Touchpad and touchscreen gestures").

The fork is kept rebasable: new logic lives in new files, and edits in upstream files are short
and marked with a `// ashd:` comment (or a `ashd:` doc comment on new fields).

## What canvas mode is

A workspace is in one of two modes (`niri_ipc::WorkspaceMode`):

- **Strip** – stock niri scrollable tiling.
- **Canvas** – all normal windows float on an unbounded 2D plane. The output shows a viewport
  onto the plane defined by an offset and a zoom:

  ```text
  view  = (plane - offset) * zoom
  plane = view / zoom + offset
  ```

Behaviour in canvas mode:

- Zoom steps `0.4 0.5 0.62 0.75 0.9 1.0` (configurable). A workspace gets `default-zoom` (0.62)
  the first time it enters canvas mode and remembers its zoom afterwards. Zoom in/out step through
  the list around an optional anchor (view point that stays fixed; the working area centre when
  not given). `canvas-set-zoom` clamps to the step range. Fit picks offset and zoom so that all
  (non-pinned) windows are visible with 48 px padding, clamped to the step range and never above
  1.0. Home pans to offset (0, 0) keeping the zoom.
- Pan by `pan-step` view pixels (divided by zoom on the plane) in four directions, pan to an
  absolute plane offset, fly to a window (centre it in the working area, keeping the zoom).
- Keyboard focus changes (directional focus actions, focus by id through IPC, focus-previous,
  alt-tab) recentre the view on the newly focused window with the pan spring ("reveal"). Pointer
  focus (click, focus-follows-mouse) never recentres.
- Moving a window with the keyboard (`move-column-left/right`, `move-window-up/down` and their
  variants, `move-floating-window`) past the viewport edge pushes the view along (minimal pan,
  16 px margin).
- A window can be pinned: it keeps its position on screen while the view pans (it scales with the
  canvas and its unscaled position is kept while zooming).
- Fullscreen and maximize keep niri semantics: the window leaves the plane for the scrolling
  space, covers the output at scale 1 regardless of the zoom (while it is focused the canvas is
  hidden; focusing a canvas window, e.g. `focus-floating`, shows the canvas on top again), and
  returns to its exact plane position afterwards.
- New windows open centred in the current viewport at their natural size; several in a row
  cascade by 32 plane px. Windows moved from another workspace land at the viewport centre
  (see limitations for strip-floating windows). Interactive drops land where they are dropped.
- Strip → canvas: the strip arrangement (column order, widths, full-width, tabbed display, tile
  order and heights, active tile/column, which windows are floating) is saved; each tile is put on
  the plane exactly at its current on-screen position (or its remembered plane position from the
  previous canvas session), then the view animates to the canvas zoom centred on the focused
  window.
- Canvas → strip: columns are rebuilt from the saved arrangement; windows unknown to it are
  appended ordered by plane x (windows with an `open-floating true` rule stay floating). Plane
  positions and the zoom are remembered so that toggling back restores the canvas layout.
  Windows that were floating in strip mode stay floating in strip mode after a round trip.
- Animations: pan/fly-to spring (damping 1.0, stiffness 500), zoom spring (1.0, 600), epsilon
  0.0001. No bounce.
- Borders and focus rings: once the zoom settles below 1, the canvas windows get an effective
  `border`/`focus-ring` width of `max(width, ceil(1 / (zoom * output_scale)))` so that the frame
  stays at least one physical pixel wide; the focused window keeps its focus ring / active colour.
- Off-screen canvas tiles are culled from rendering (with a margin of half the view size for
  shadows and popups).

## Config

```kdl
layout {
    // "strip" (default, stock niri) or "canvas": mode of newly created workspaces.
    default-workspace-mode "strip"

    canvas {
        default-zoom 0.62
        zoom-steps 0.4 0.5 0.62 0.75 0.9 1.0
        pan-step 120
        wheel-zoom-factor 1.2   // Mod+scroll zoom per wheel notch, 1..4; 1 = off (binds get it)
        smooth-zoom-out true    // filter minified window contents (false: bilinear)
        rescale-clients true    // windows render at output scale × zoom once the zoom settles
        title-labels true       // constant-size title labels when zoomed out
        title-labels-below 0.7  // zoom below which they fade in (fully shown 0.1 lower)
        title-labels-size 12    // label text size, logical px (4..72)
    }
}

animations {
    canvas-pan {
        spring damping-ratio=1.0 stiffness=500 epsilon=0.0001
    }
    canvas-zoom {
        spring damping-ratio=1.0 stiffness=600 epsilon=0.0001
    }
    canvas-wheel-zoom {         // Mod+scroll zoom
        spring damping-ratio=1.0 stiffness=1200 epsilon=0.0001
    }
}
```

See "Zoom feel and zoom-out quality" for the wheel, filter and label options, and "Crisp zoom"
for `rescale-clients` (and the `rescale-on-canvas` window rule).

`default-workspace-mode` and `canvas {}` are regular `layout` options, so they merge per output
(`output { layout { ... } }`) and per named workspace (`workspace "x" { layout { ... } }`) like
the other layout options. Zoom steps are sorted and deduplicated, values are clamped to
`0.05..=4`, and `default-zoom` is clamped into the step range. Canvas animations accept every
form the other animations accept (`off`, spring, easing).

Binds / actions (`niri msg action <name>`; canvas-only actions are no-ops on strip workspaces):

| Bind action | IPC action | Notes |
| --- | --- | --- |
| `toggle-workspace-mode` | `ToggleWorkspaceMode {}` | focused workspace |
| `set-workspace-mode "canvas"` | `SetWorkspaceMode { mode }` | `strip` / `canvas` |
| `canvas-pan-left` / `-right` / `-up` / `-down` | `CanvasPanLeft {}` … | one `pan-step` |
| `canvas-pan-to X Y` | `CanvasPanTo { x, y }` | offset becomes (X, Y): the view's top-left shows that plane point |
| `canvas-zoom-in` / `canvas-zoom-out` | `CanvasZoomIn { at_cursor }` / `CanvasZoomOut { at_cursor }` | next/previous zoom step (`at-cursor=true`: around the pointer) |
| `canvas-set-zoom Z` | `CanvasSetZoom { zoom }` | clamped |
| `canvas-fit` | `CanvasFit {}` | |
| `canvas-home` | `CanvasHome {}` | |
| `canvas-fly-to-window` | `CanvasFlyToWindow { id }` | `--id` optional |
| `toggle-window-pinned` | `ToggleWindowPinned { id }` | `--id` optional |
| `hide-window` | `HideWindow { id }` | `--id` optional; to the scratchpad (hidden workspace) |
| `unhide-window` | `UnhideWindow { id }` | `--id` optional, default most recently hidden |

The scratchpad is a named workspace with `hidden` (see "Hidden workspaces" below):

```kdl
workspace "scratch" {
    hidden
}
```

Pointer/gesture and decoration actions and options are listed in their own sections below.
All new variants are appended at the end of both `Action` enums.

IPC state: `niri_ipc::Workspace` has a new `mode: WorkspaceMode` field with `#[serde(default)]`
(old replies without it parse as `Strip`). A mode change sends `WorkspaceModeChanged`; see
"IPC for the shell" below for the canvas/strip view state and the scratchpad.

## Coordinate model and architecture

Three logical-pixel spaces exist on a canvas workspace (`src/layout/canvas.rs` module docs):

- **plane** – unbounded canvas coordinates; window positions live here.
- **unscaled view** (`u = plane - offset`) – what the floating space reports to the rest of the
  layout (`tiles_with_offsets()`, `tiles_with_render_positions()`, hit positions, popup target
  rects, interactive-move positions). At zoom 1 this *is* the view, so every stock code path
  (input, popups, interactive move/resize) works unchanged at 100%.
- **view** – `u * zoom`, what is on the output. Rendering wraps the floating space's elements in
  a `RescaleRenderElement` around the workspace origin (new `WorkspaceRenderElement::Canvas`
  variant); hit-testing divides by the zoom.

The canvas is the workspace's own `FloatingSpace` switched into *unbounded* mode
(`FloatingSpace::set_canvas_mode(Some(transform))`): per-tile `Data` keeps plane coordinates
without the Mutter-style on-screen clamping, size-fraction positions (`Tile::floating_pos`) are
relative to the visible part of the working area, and pinned tiles store unscaled view
coordinates. `Workspace` owns a `WorkspaceCanvas` (mode, `CanvasView`, saved
`StripArrangement`, memory of the last canvas session) and pushes the current transform into
the floating space every frame. In canvas mode the scrolling space only holds fullscreen or
maximized windows (all with `restore_to_floating`, so they return to the plane).

### New files

| File | Content |
| --- | --- |
| `src/layout/canvas.rs` | `CanvasTransform`, `CanvasView` (springs, retargeting), math helpers (`next_zoom_step`, `fit_transform`, `push_to_contain`, `compensated_frame_width`), `WorkspaceCanvas`, `CanvasMemory`, `CanvasPanDirection`, Layout-level canvas API, unit tests |
| `src/layout/workspace/canvas_ext.rs` | child module of `workspace`: all new `impl Workspace` methods (mode switching, view ops, hooks for add/remove/render/hit-test, invariants) |
| `src/layout/floating/canvas_mode.rs` | child module of `floating`: unbounded mode, plane accessors, pinning |
| `src/layout/scrolling/strip_snapshot.rs` | child module of `scrolling`: `StripArrangement`/`SavedColumn`, snapshot and rebuild of columns |
| `src/input/canvas_actions.rs` | `State::do_canvas_action`, `CanvasActionHook` (reveal / edge-push after keyboard actions) |
| `src/layout/tests/canvas.rs` | layout-level canvas tests |
| `niri-config/src/canvas.rs` | `Canvas`/`CanvasPart`, `CanvasPanAnim`/`CanvasZoomAnim`, parse tests |
| `niri-ipc/src/canvas.rs` | `WorkspaceMode`, `CanvasViewState`, `StripViewState` |
| `src/layout/scratch.rs` | hidden (scratchpad) workspaces: `ScratchOrigin`, Layout-level `hide_window`/`unhide_window`/`hidden_windows` |
| `src/layout/workspace/scratch_ext.rs` | child module of `workspace`: `is_hidden`/`set_hidden`, origin hooks for tiles entering/leaving a workspace |
| `src/input/scratch_actions.rs` | `State::do_scratch_action` (`hide-window`, `unhide-window`), `Niri::hides_dropped_windows_at` (drop on the scratchpad panel) |
| `src/layout/tests/scratch.rs` | hidden workspace tests |
| `src/layout/ws_by_index.rs` | `create-workspaces-by-index`: creating workspaces by index, trailing-only clean-up (see "Workspaces by index") |
| `src/layout/tests/ws_by_index.rs`, `src/tests/ashd_mru.rs` | by-index layout tests; recent-windows quick-tap tests |

### Upstream files touched

| File | Change | Why |
| --- | --- | --- |
| `src/layout/workspace.rs` | `canvas` field + init (2 constructors call `apply_default_mode()`); `mod canvas_ext`; `Canvas` render element variant; hooks in `advance_animations`, `are_animations_ongoing`, `are_transitions_ongoing`, `update_render_elements` (view rect), `update_config`/`set_view_size` (frame-compensated floating options, zoom re-clamp), `add_tile` (canvas placement), `add_tile_to_column`/`add_column` (spill onto plane), `remove_tile` (forget plane pos), `resolve_default_width/height`, `new_window_size`, `configure_new_window` (canvas windows open floating-sized), `toggle_window_floating` split into a guard + `_impl` (canvas windows cannot leave the plane; fullscreen uses `_impl`), `tiles_with_ipc_layouts` (view coords), `active_window_visual_rectangle`, `render_floating`, `window_under`, `resize_edges_under`, `scrolling_insert_position` (drops land on the plane), `remove_active_column` (forget plane pos), `set_fullscreen`/`set_maximized` (canvas windows always restore to the plane), `refresh` (windows un-maximized by a column action go back onto the plane), `is_floating_visible` (a focused fullscreen/maximized window hides the canvas), `floating_logical_to_size_frac` (view → unscaled for drops), `verify_invariants` | the workspace is where strip/canvas dispatch happens |
| `src/layout/floating.rs` | `canvas` field on the space and `canvas`/`pinned` on `Data`; unbounded branch in `recompute_logical_pos`/`set_logical_pos`; `tiles_with_offsets(_mut)` subtract the offset; size-fraction area, popup target rect, default floating position, centring and clamping use the visible area; add/remove keep exact plane positions; directional focus uses consistent centres; render culling; `mod canvas_mode`; invariants | unbounded plane mode of the floating space |
| `src/layout/tile.rs` | `canvas_plane_pos` field | exact plane position across fullscreen round trips |
| `src/layout/scrolling.rs` | `mod strip_snapshot` + re-export | arrangement snapshot needs private column fields |
| `src/layout/mod.rs` | `pub mod canvas`; interactive move begin/end multiply by the canvas zoom | Mod+drag at zoom ≠ 1 keeps the pointer ratio and animates from the right place |
| `src/layout/monitor.rs` | `move_column_to_workspace` tolerates the column not existing afterwards | a column moved onto a canvas is spilled onto the plane |
| `src/layout/tests.rs` | new `Op`s, strategies, `default_workspace_mode` in random layout parts, `mod canvas`, canvas ops in the exhaustive op lists | randomized coverage |
| `src/input/mod.rs` | `mod canvas_actions`; one match arm for the canvas actions; hook before/after the action match | actions + reveal / edge-push for keyboard actions |
| `src/niri.rs` | `State::focus_window` reveals | focus by id / previous / alt-tab |
| `src/ipc/server.rs` | `Workspace.mode`, change detection | IPC |
| `niri-ipc/src/lib.rs` | `mod canvas`, `Workspace.mode`, new `Action` variants | IPC |
| `src/layout/monitor.rs` (scratchpad) | visual workspace indices for switch animations/gestures/render geometry, hidden workspaces skipped by up/down navigation and filtered from render/hit-test iterators, `ensure_active_visible`, activation guard | hidden workspaces |
| `src/layout/mod.rs` (IPC/scratchpad) | `pub mod scratch`; `activate_window(_without_raising)` ignore hidden windows and compare gesture indices visually; `update_config` sets `hidden`; `add_output` keeps the active workspace visible | hidden workspaces |
| `src/layout/workspace.rs` (IPC/scratchpad) | `hidden` field + init, cleared by `unname`; `mod scratch_ext`; origin hooks in `add_tile`, `remove_tile`, `remove_active_column`, `add_column`; `tiles_with_ipc_layouts` uses `canvas_floating_ipc_layouts` | hidden workspaces, canvas IPC fields |
| `src/layout/tile.rs` | `scratch_origin` field; `ipc_layout_template` fills the new `WindowLayout` fields | scratchpad origin travels with the window |
| `src/layout/workspace/canvas_ext.rs`, `floating/canvas_mode.rs`, `scrolling/strip_snapshot.rs` | `canvas_floating_ipc_layouts`, `canvas_stored_positions`, `ipc_column_xs` (read-only) | IPC |
| `src/ipc/{server,client}.rs`, `src/cli.rs` | canvas/strip view diffing, `CanvasViews` request, `WorkspaceModeChanged`, new fields; `niri msg canvas-views` | IPC |
| `src/ui/mru.rs` | skip hidden workspaces | scratchpad |
| `src/input/mod.rs` (scratchpad) | `mod scratch_actions`; one match arm | actions |
| `src/input/move_grab.rs` (scratchpad) | `on_ungrab`: hide a window released over a `hide-dropped-windows` layer surface | drop to hide |
| `src/layer/mod.rs`, `niri-config/src/{layer_rule,lib}.rs` (scratchpad) | `hide-dropped-windows` layer rule property (+ the `parse` snapshot field) | drop to hide |
| `niri-config/src/workspace.rs` | `hidden` flag + parse tests | config |
| `src/layout/{monitor,mod}.rs`, `niri-config/src/{layout,workspace,lib}.rs` (by index) | see "Workspaces by index" | `create-workspaces-by-index` |
| `niri-config/src/{lib,layout,animations,binds}.rs` | `mod canvas`, layout/animation fields, `Animation::decode_node` made `pub(crate)`, new bind actions; the big `parse` snapshot gained the new default fields | config |

## Public API for follow-up work

`CanvasTransform` (`crate::layout::canvas`): `offset`, `zoom`, `view_to_plane`, `plane_to_view`,
`plane_to_unscaled`, `unscaled_to_plane`, `view_rect_to_plane`, `plane_rect_to_view`,
`visible_plane_rect(view_size)`, `centered_on(plane, view_point, zoom)`,
`zoomed_around(anchor_view, zoom)`, `panned_by_view(delta)`.

`CanvasView`: `current()` (what is rendered/hit-tested), `target()` (where it settles),
`is_animating()`, `is_zoom_animating()`, `animate_to(clock, target, focus_view, pan_cfg,
zoom_cfg)` (retargets from the current state; the plane point under `focus_view` moves
linearly with the pan spring while the zoom follows the zoom spring), `jump_to(t)`,
`advance()`.

`Workspace` (all canvas-only operations are no-ops in strip mode):

- queries: `mode()`, `is_canvas()`, `canvas_view() -> Option<&CanvasView>`,
  `canvas_transform()` / `canvas_target_transform() -> Option<CanvasTransform>`,
  `canvas_zoom()` (1.0 in strip mode), `canvas_is_zoomed()`, `canvas_view_to_plane(view)`,
  `canvas_plane_to_view(plane)`, `canvas_window_plane_rect(id)`, `is_window_pinned(id)`,
  `view_size()`, `working_area()`;
- mode: `toggle_mode()`, `set_mode(mode)`;
- view: `canvas_pan(dir)`, `canvas_pan_to(plane_offset)`, `canvas_zoom_step(zoom_in,
  anchor_view)`, `canvas_set_zoom(zoom, anchor_view)`, `canvas_fit()`, `canvas_home()`,
  `canvas_fly_to_window(id)`, `canvas_reveal_window(id)`, `canvas_edge_push(id)`,
  `toggle_window_pinned(id)`.

`Layout` (focused workspace unless an id is given): `toggle_workspace_mode()`,
`set_workspace_mode(mode)`, `canvas_pan(dir)`, `canvas_pan_to(p)`, `canvas_zoom_in(anchor)`,
`canvas_zoom_out(anchor)`, `canvas_set_zoom(z, anchor)`, `canvas_fit()`, `canvas_home()`,
`canvas_fly_to_window(Option<&id>)`, `canvas_reveal_window(&id)`, `canvas_edge_push(&id)`,
`toggle_window_pinned(Option<&id>)`, `is_window_pinned(&id)`. Anchors are view coordinates
relative to the workspace (for zoom-at-cursor: pointer position within the output minus the
workspace render geometry origin, divided by the overview zoom).

`FloatingSpace`: `canvas_transform()`, `set_canvas_mode(Option<CanvasTransform>)`,
`set_canvas_transform(t)`, `canvas_plane_rects()`, `canvas_plane_rect(id)`,
`set_canvas_plane_pos(id, plane, animate)`, `is_pinned(id)`, `set_pinned(id, bool)`.

### Pointer input under zoom

Implemented, see "Canvas pointer input" below. `Workspace::canvas_window_under()` returns
`HitType::ScaledInput { win_pos, zoom }` (view coordinates) for hits on canvas windows at
zoom ≠ 1, and `Niri::contents_under()` turns it into a pointer focus with scaled surface-local
coordinates.

### IPC

Implemented, see "IPC for the shell" below.

## IPC for the shell: canvas views, strip views, scratchpad

Everything here is append-only and backward compatible: new struct fields carry
`#[serde(default)]` (old payloads without them parse; a new client against an old compositor
sees the defaults), new `Request`/`Response`/`Event`/`Action` variants are appended at the end.
A vendored *old* `niri-ipc` fails to parse the new event variants, so the shell's copy must be
updated together with the compositor (unknown events can be skipped by parsing each line as
`serde_json::Value` first).

### New fields

| Type | Field | Meaning |
| --- | --- | --- |
| `Workspace` | `mode: WorkspaceMode` (`"Strip"` / `"Canvas"`) | window arrangement mode (existed) |
| `Workspace` | `is_hidden: bool` | hidden (scratchpad) workspace, see below |
| `Window` | `hidden_from_workspace_id: Option<u64>` | while the window is on a hidden workspace: the (still existing) workspace it was hidden from; `null` if unknown (opened there) or gone |
| `WindowLayout` | `pos_in_canvas: Option<(f64, f64)>` | top-left of the tile on the canvas plane, for windows on a canvas plane. Plane units = unscaled logical px; the size on the plane is `tile_size`. Does not change while the view pans/zooms |
| `WindowLayout` | `is_pinned: bool` | pinned canvas window (stays on screen while panning) |

`WindowLayout.tile_pos_in_workspace_view` of canvas windows is in real (zoomed) view
coordinates *at the settled view* (target transform), and `null` for tiles outside it — the same
"stationary" semantics as strip windows, so a pan or zoom animation produces one
`WindowLayoutsChanged` batch (when the target changes), not one per frame. For live positions
during an animation combine `pos_in_canvas` with `CanvasViewChanged`:
`view = (pos_in_canvas - offset) * zoom`. Fullscreen/maximized windows of a canvas workspace are
not on the plane (`pos_in_canvas: null`).

```json
{"id":7,"title":"foot","app_id":"foot","pid":4242,"workspace_id":3,"is_focused":true,
 "is_floating":true,"is_urgent":false,
 "layout":{"pos_in_scrolling_layout":null,"tile_size":[802.0,602.0],"window_size":[800,600],
           "tile_pos_in_workspace_view":[611.0,224.0],"window_offset_in_tile":[1.0,1.0],
           "pos_in_canvas":[559.0,239.0],"is_pinned":false},
 "focus_timestamp":{"secs":5321,"nanos":12000000},"hidden_from_workspace_id":null}
```

### Canvas views

`CanvasViewState` (`niri_ipc::CanvasViewState`, also in `niri_ipc::canvas`):

```json
{"workspace_id":3,"offset":[-411.5,-120.25],"zoom":0.62,
 "target_offset":[-300.0,-120.25],"target_zoom":0.62,
 "view_size":[1920.0,1080.0],"animating":true,
 "regions":[{"name":"notes","x":-400.0,"y":0.0,"w":800.0,"h":600.0}]}
```

`regions` (serde default `[]`) are the named plane rectangles of the workspace (config
`canvas { region ... }` plus `canvas-add-region` / `canvas-remove-region`), in plane units, for
the minimap. A region change is sent right away as a `CanvasViewChanged` for that workspace.

`view = (plane - offset) * zoom`, `plane = view / zoom + offset`; view coordinates are logical
px relative to the workspace's top-left on its output (= the output for the active workspace
outside the overview). `view_size` is the output size. `offset`/`zoom` are what is on screen
right now, `target_*` where the view settles.

- `Request::CanvasViews` → `Response::CanvasViews(Vec<CanvasViewState>)`: every canvas-mode
  workspace (hidden ones included), read live on the compositor thread.
  Request JSON: `"CanvasViews"`. CLI: `niri msg canvas-views` / `niri msg --json canvas-views`.
- `Event::CanvasViewsChanged { views }`: the full set; sent on event-stream connect and
  whenever a workspace enters/leaves canvas mode or a canvas workspace is created/removed.
- `Event::CanvasViewChanged { view }`: one workspace's view changed. While the view animates
  (pan, zoom, fit, reveal, edge-push, pan/zoom gestures), changes are sent **at most once per
  frame of the workspace's output** (compared against the last sent state in the IPC refresh,
  keyed on the output's frame-callback sequence). The state where the animation ends
  (`animating: false`) and view-size changes are always sent right away.

```json
{"CanvasViewsChanged":{"views":[{"workspace_id":3,"offset":[0.0,0.0],"zoom":1.0,"target_offset":[-588.4,-331.9],"target_zoom":0.62,"view_size":[1920.0,1080.0],"animating":true}]}}
{"CanvasViewChanged":{"view":{"workspace_id":3,"offset":[-300.1,-169.3],"zoom":0.71,"target_offset":[-588.4,-331.9],"target_zoom":0.62,"view_size":[1920.0,1080.0],"animating":true}}}
{"CanvasViewChanged":{"view":{"workspace_id":3,"offset":[-588.4,-331.9],"zoom":0.62,"target_offset":[-588.4,-331.9],"target_zoom":0.62,"view_size":[1920.0,1080.0],"animating":false}}}
```

- `Event::WorkspaceModeChanged { id, mode }` replaces the full `WorkspacesChanged` that a mode
  toggle used to send: `{"WorkspaceModeChanged":{"id":3,"mode":"Canvas"}}`. It is followed by
  `CanvasViewsChanged` / `StripViewsChanged` (the sets changed) and `WindowLayoutsChanged`
  (windows got or lost `pos_in_canvas`).

Reducer: `niri_ipc::state::EventStreamState` has two new parts, `canvas: CanvasState`
(`views: HashMap<workspace id, CanvasViewState>`) and `strip: StripState`
(`views: HashMap<workspace id, StripViewState>`); `WorkspacesState` applies
`WorkspaceModeChanged`.

### Strip header

Column order, widths and the focused column are derivable from the existing data:
`WindowLayout.pos_in_scrolling_layout` = (column, tile), 1-based; the column width is the
`tile_size.0` of its tiles; the focused column is the one of the workspace's
`active_window_id` (or of the window with `is_focused`). What was missing is the *live* scroll
position, now in `StripViewState`:

```json
{"workspace_id":1,"view_offset":812.3,"target_view_offset":976.0,
 "working_area_width":1920.0,"column_xs":[0.0,976.0,1952.0]}
```

Strip coordinates: x = 0 at the left edge of the first column, columns separated by the gaps;
`column_xs[i]` is the strip x of column `i + 1`. Column `i + 1` is drawn at workspace view x
`column_xs[i] - view_offset` right now (the tile's own x offset inside its column aside).
`target_view_offset` is where the view settles.

- `Event::StripViewsChanged { views }`: full set (all strip-mode workspaces); sent on connect and
  whenever the set changes.
- `Event::StripViewChanged { workspace_id, view_offset, target_view_offset, working_area_width,
  column_xs }`: one workspace changed. Scrolling animations and gestures are limited to one event
  per output frame; the settled position and column-layout/working-area changes are sent
  immediately. `{"StripViewChanged":{"workspace_id":1,"view_offset":900.0,"target_view_offset":976.0,"working_area_width":1920.0,"column_xs":[0.0,976.0,1952.0]}}`

### Hidden workspaces (scratchpad)

```kdl
workspace "scratch" {
    hidden
}
```

A named workspace with `hidden` keeps its place in its monitor's workspace list, but it does
not count for index references: `focus-workspace N`, `move-window/column-to-workspace N`,
`move-workspace-to-index N`, `set/unset-workspace-name` with an index and IPC `Workspace.idx` use
1-based *visual* indices over the visible workspaces of the monitor (see "Workspace indices"
below). Hidden workspaces have IPC `idx` 0 and are addressed by name or id. Moreover:

- it never becomes the active workspace: `focus-workspace "scratch"` (by name or id) is a
  **no-op** (it may still move the focus to the monitor the scratch workspace is on);
  `focus-workspace-up/down`, `focus-window-or-workspace-up/down`, `focus-workspace-previous`,
  `move-window/column-to-workspace-up/down`, `move-workspace-up/down`, workspace-switch
  gestures (touchpad, mouse, DnD edge scroll in the overview) and their bounds skip it;
- it is not rendered and takes no space, normally and in the overview (switch animations and
  gestures run in "visual" indices that count only visible workspaces);
- its windows are not in the recent-windows switcher; activation (`focus-window --id`,
  xdg-activation / urgency, focus-follows-mouse) does not show or focus them;
- it is never removed while it is named (its config entry keeps it); unnaming it (config entry
  removed, `unset-workspace-name`) makes it a normal workspace. Adding `hidden` to the config entry
  of the currently active workspace moves the monitor to the nearest visible workspace.

Hiding and showing:

| Bind action | IPC action | Behaviour |
| --- | --- | --- |
| `hide-window` | `HideWindow { id }` (`--id` optional, default focused) | to the first hidden workspace of the window's monitor (else of any monitor), without following it |
| `unhide-window` | `UnhideWindow { id }` (`--id` optional, default *most recently hidden*) | back to the workspace it was hidden from if that still exists (else the focused workspace), then focused like `focus-window --id` |

Dropping a window on the shell's scratchpad panel hides it too: a window released at the end of
an interactive move (Mod+drag, title-bar drag, client move) over a top/overlay layer surface whose
layer rules say `hide-dropped-windows true` is hidden like `hide-window` (the test is the surface's
drawn geometry, so a sliding edge panel counts where it is drawn). It goes by where the window is held
(`Niri::interactive_move_hide_target`), by the mouse or by a finger, in the overview too. ashd's NixOS module adds the
rule for `^ashd-scratchpad$`. While the moved window is over such a surface, the surface is tinted
with the `insert-hint` colour (drawn above the overlay layer: the moved window itself is drawn
under the top and overlay layers there) and the strip's own insert hint is not drawn; `insert-hint
{ off; }` turns the tint off too.

The generic actions work too and remember the origin the same way, e.g.
`niri msg action move-window-to-workspace --window-id 7 --focus false scratch` to hide and
`niri msg action move-window-to-workspace --window-id 7 3` + `niri msg action focus-window --id 7`
to show. Every window carries where it was last removed from (workspace and, on a canvas, its
plane position): returning from a hidden workspace to *that* canvas puts it back at its plane
position; any other canvas gets it at the viewport centre; a strip workspace gets it as a new
column right of the focused one.

For the scratchpad list: `Windows` / `WindowOpenedOrChanged` report hidden windows with the
hidden workspace's `workspace_id` and `hidden_from_workspace_id`; `Workspace.is_hidden` tells
which workspaces are hidden. `niri msg workspaces` lists them last, with `-` instead of an
index, marked `(hidden)` (and canvas ones `(canvas)`).

The ext-workspace protocol (`ext_workspace.rs`) does not announce hidden workspaces; its
coordinates and the default names of unnamed workspaces use the visual index.

## Building and running nested

There is no global Rust on the dev machine; use the flake's dev shell:

```sh
nix develop               # or: nix print-dev-env > env.sh; source env.sh (bash)
export CARGO_TARGET_DIR=$HOME/.cache/niri-target   # optional: keep build output out of the tree
cargo build -j 6
cargo test -j 6 --workspace
RUN_SLOW_TESTS=1 cargo test -j 6 --release --lib layout::   # randomized + exhaustive layout tests
cargo clippy -j 6 --workspace --all-targets
cargo fmt --all -- --check
```

Never run a development build against the live session (no TTY/DRM, never with the inherited
`WAYLAND_DISPLAY` or `NIRI_SOCKET`). Runtime checks use the nested session of the ashd test
harness (`nix-new/ashd/xtask`, see its README): `NIRI=<debug niri> SWAY=… cargo xtask nested
start --niri-config test.kdl` prints a root `/tmp/ashd-nested.XXXXXX`; `cargo xtask nested env
<root>` gives the scrubbed environment (headless sway, niri on winit inside it, private
`XDG_RUNTIME_DIR`). Before every `niri msg …` check that `NIRI_SOCKET` lies under that root.
Pointer and keyboard input can be driven with any `zwlr_virtual_pointer_v1` /
`zwp_virtual_keyboard_v1` client connected to the nested `WAYLAND_DISPLAY` (in the nested
session Mod is Alt). `niri msg action screenshot-screen --path <file> --copy-to-clipboard false
--notify false` takes stills.

## Known limitations and deviations

- Mod+drag of a canvas window: the dragged tile is semi-transparent (canvas windows count as
  tiled once they leave the workspace, so that moving them to a strip workspace tiles them).
  Pointer-input limitations under zoom are listed in "Canvas pointer input".
- Deviation: a window that is floating on a *strip* workspace and moved by keyboard onto a
  canvas keeps its relative position in the viewport (stock floating semantics) instead of
  landing at the viewport centre; tiled windows and windows from other canvases land centred.
- Pinned windows scale with the canvas; their unscaled view position is kept, so zooming moves
  them towards the view origin.
- Frame width compensation applies to the layout-level and the window-rule `border`/`focus-ring`
  widths. It is applied when the zoom settles, so frames are thin during the zoom animation.
- `toggle-window-floating`, `move-window-to-floating/tiling` are no-ops for canvas windows. Column
  actions (consume/expel, column width presets, tabbed display) act on the floating window like
  on a stock floating window, or do nothing.
- Windows opened while in canvas mode become strip columns with a fixed width equal to their
  current width when going back to strip mode (unless `open-floating true`).
- In the overview, canvas windows outside the viewport show next to the workspace horizontally,
  like strip columns do (niri only crops vertically there).
- Render culling keeps tiles within half a view size of the viewport; popups extending further
  from an off-screen parent are not drawn.
- Changing `default-workspace-mode` affects workspaces created afterwards only.
- Performance was not measured with a profiler; see "Hot path" under "Fork polish" for CPU
  numbers of the nested debug build. Every canvas frame re-renders all visible canvas tiles
  (positions change every frame), the same cost class as a strip view-offset animation.

## Follow-ups

- ~~Scaled pointer input, Mod+drag pan, Mod+wheel zoom-at-cursor~~: done, see "Canvas
  pointer input" below. Open: touch input and pointer constraints at zoom ≠ 1.
- ~~IPC events and requests; hidden scratchpad workspace~~: done, see "IPC for the shell" above.
- ~~Plane grid / dot background, named regions, title strips~~: done, see "Decorations" below.
- ~~Pinned window close animation moving with the plane~~: fixed, see "Strip ↔ canvas transition".

## Canvas pointer input

Real pointer input to windows at any canvas zoom, mouse/touchpad pan and zoom.

### Behaviour

- **Scaled input.** Clicks, motion, scroll, enter/leave and drag-and-drop reach canvas windows
  at any zoom with surface-local coordinates `(pos − win_view_pos) / zoom`. Popups and
  subsurfaces are hit-tested in the same unscaled window coordinates (`Window::surface_under`
  with `WindowSurfaceType::ALL`), so they are consistent with what is drawn. While a button is
  held (implicit grab, e.g. selecting text by dragging), motion keeps being scaled, also outside
  the window. Relative-pointer deltas are divided by the zoom. The cursor image is not scaled.
  At zoom 1 hits are the stock `HitType::Input`, bit-identical to upstream.
- **Drag-and-drop** onto scaled windows targets the right surface with scaled coordinates
  (smithay's DnD grab uses the per-motion focus location, see the mechanism below).
- **Interactive move** (Mod+LMB, or a client move request): over a canvas workspace the dragged
  tile is drawn at that canvas's zoom (and scaled input hit-tests it), so the grabbed point stays
  under the pointer and the window lands exactly where it is drawn. Over strip workspaces or the
  overview it is drawn as before.
- **Interactive resize** (Mod+RMB, double-click gestures, and client resize requests from CSD
  edges): resize edges are found through the zoom, and pointer deltas are divided by the zoom
  for canvas windows (pinned ones too).
- **Mouse pan** (`src/input/canvas_pan_grab.rs`, `CanvasPanGrab`): Mod+MMB anywhere on a canvas
  workspace (instead of the stock view-offset / workspace-switch gesture) and Mod+LMB on the
  empty plane (also over background/bottom layer surfaces, not over top/overlay ones) pan the
  canvas 1:1 with the pointer (plane delta = view delta / zoom, f64, no rounding). Relative
  motion is preferred and the pointer wraps around the output edges in both axes, like the stock
  Mod+MMB view-offset gesture. On release the view glides with the release velocity: two
  `SwipeTracker`s (x, y) measure it, and the view decelerates exponentially from it
  (`Animation::decelerate`, niri's touchpad rate 0.997/ms, so about a third of a second's worth
  of the release speed; `CanvasView::glide`). It used to be the pan spring started at the
  release velocity, but that velocity is far below the spring's own (stiffness 500 → ω ≈ 22/s
  vs ~3/s), so the view sped up to ~2.7× the hand's speed right after letting go. A release
  more than `GLIDE_REST` (50 ms) after the last motion does not glide at all: the tracker keeps
  150 ms of history, so stopping and then letting go used to drift on. No glide while a zoom
  animation runs, or with the pan animation `off`.
- **Touchpad**: on a canvas workspace the horizontal 3-finger swipe (the one that scrolls the
  strip) pans the canvas in 2D (both axes, `working-area width / 1200` view px per unit like the
  strip gesture), with the same glide on release (none if libinput cancels the gesture). The
  vertical 3-finger swipe still switches workspaces; 4 fingers still open the overview.
  (Superseded: on a canvas the 3-finger swipe now pans in any direction, and 4 fingers open /
  close the overview or switch workspaces horizontally, see "Touchpad and touchscreen
  gestures".)
- **Pinch zoom**: a touchpad pinch over a canvas zooms continuously around the cursor (zoom =
  start zoom × pinch scale, with `pinch-sensitivity`, clamped to `zoom-steps`) when it starts
  over the empty plane (Mod or not). (Superseded: 3+ finger and Mod pinches over windows no
  longer zoom; over a window a pinch goes to the window, Mod + pinch resizes it, see "Touchpad
  and touchscreen gestures".) Frame-width compensation is applied when the pinch ends.
- **Zoom at cursor**: `canvas-zoom-in at-cursor=true` / `canvas-zoom-out at-cursor=true`
  (IPC: `CanvasZoomIn { at_cursor }`, CLI `--at-cursor`, `serde(default)`) step the zoom of the
  canvas workspace under the cursor keeping the plane point under the cursor fixed; without the
  flag, or when the cursor is not over a canvas, they act on the focused workspace around the
  working area centre as before.
- **`if-canvas`** (config only): `if-canvas { <canvas action>; <strip action>; }` runs the
  first child if the focused workspace is a canvas and the second (optional) one otherwise, so
  one key does different things per mode. One or two children, otherwise a config error.
- **Focus-follows-mouse and warp**: FFM targets the window drawn under the pointer at any zoom
  and never recentres the view (pointer focus never reveals). warp-mouse-to-focus (and the
  tablet's map-to-focused-window) use the active canvas window's rectangle at the *target* view,
  so after a keyboard reveal the pointer lands where the window ends up.

Mod+scroll over a canvas zooms natively (continuous, see "Zoom feel and zoom-out quality");
the wheel binds below only fire where that does not apply (strip workspaces, the bar, the
overview). Recommended binds (not in the default config; wheel binds are user config):

```kdl
binds {
    // Mod+wheel: switch workspaces on strip ones (the canvas branch is a fallback).
    Mod+WheelScrollUp   cooldown-ms=150 { if-canvas { canvas-zoom-in  at-cursor=true; focus-workspace-up;   }; }
    Mod+WheelScrollDown cooldown-ms=150 { if-canvas { canvas-zoom-out at-cursor=true; focus-workspace-down; }; }
}
```

### Mechanism

- `HitType::ScaledInput { win_pos, zoom }` (appended to the enum; `win_pos` is the buffer
  origin as drawn, `offset_win_pos` shifts it, `to_activate` downgrades it, `HitType::scaled(z)`
  converts an unscaled `Input` hit). `Monitor::window_under` downgrades it in the overview like
  every other hit.
- `niri::scaled_surface_under()`: `local = (pos − win_pos)/zoom − subsurface_offset`, and the
  focus location handed to smithay is `pos − local`, so smithay's `pos − location` yields the
  scaled local position. It depends on `pos`; this works because the pointer focus is
  recomputed on every motion event (`contents_under()`), and smithay's DnD grab and xdg popup
  grab use that per-motion focus too. `ClickGrab` (implicit grab while a button is held) gets
  the zoom from `PointContents::scaled_input_zoom()` (`SeatHandler::click_grab` in
  `src/handlers/mod.rs`) and recomputes the location per motion from the surface origin at the
  press.
- Gesture state lives in `WorkspaceCanvas` (`pan_gesture: Option<CanvasPanGesture>`,
  `zoom_gesture: Option<f64>`); `CanvasView::pan_by_plane()` shifts the current and target
  transforms and a running animation's plane points together, so a zoom animation continues
  while dragging.

### API

`Layout`: `canvas_workspace_under(output, pos) -> Option<(WorkspaceId, anchor)>`,
`canvas_zoom_step_at(ws_id, zoom_in, anchor)`, `canvas_pan_gesture_begin(ws_id, is_touchpad)`,
`canvas_pan_gesture_update(delta, timestamp, is_touchpad)`,
`canvas_pan_gesture_end(Option<release_time>, Option<is_touchpad>)`,
`canvas_zoom_gesture_begin(ws_id)`, `canvas_zoom_gesture_update(scale, Option<anchor>)`,
`canvas_zoom_gesture_end()` (updates/ends return `None` when no such gesture is ongoing, else the
output to redraw). `Workspace`: the same per workspace plus `has_canvas_pan_gesture`,
`has_canvas_zoom_gesture`. `CanvasView`: `glide(clock, plane_velocity, focus, cfg)`,
`pan_by_plane(delta)`. `Niri::canvas_under_cursor()`, `Niri::pointer_over_top_layer()`,
`PointContents::{scaled_input_zoom, without_scaled_input}`.

### Files

| File | Change |
| --- | --- |
| `src/input/canvas_pan_grab.rs` (new) | `CanvasPanGrab` |
| `src/tests/canvas_input.rs` (new) | client-level tests: click/motion/leave at zoom 0.5, drag while a button is held, zoom 1 unchanged, scroll at 0.62 |
| `src/input/canvas_actions.rs` | at-cursor zoom, pinch helpers, `Niri::canvas_under_cursor`, `pointer_over_top_layer` |
| `src/input/click_grab.rs` | scaled focus location while a button is held |
| `src/input/mod.rs` | Mod+MMB / Mod+LMB canvas pan, pointer wrap, relative-motion scaling, touch fallback, touchpad 3-finger pan, pinch, `if-canvas` |
| `src/niri.rs` | `ScaledInput` in `contents_under`, `scaled_surface_under`, `PointContents` helpers, no constraint activation on scaled windows, window-cast cursor position |
| `src/handlers/mod.rs` | `click_grab` passes the zoom (3 lines) |
| `src/layout/mod.rs` | `HitType::ScaledInput`, `HitType::scaled`; interactive move drawn/hit/dropped at the canvas zoom |
| `src/layout/canvas.rs` | `CanvasView::{glide, pan_by_plane}`, gesture state, Layout API above |
| `src/layout/workspace/canvas_ext.rs` | scaled hits, `canvas_resize_edges_under`, `canvas_resize_delta`, gestures, warp rectangle at the target view |
| `src/layout/workspace.rs` | `resize_edges_under` and `interactive_resize_update` hooks (2 lines) |
| `niri-config/src/binds.rs`, `niri-ipc/src/lib.rs` | `at-cursor` flag, `if-canvas` |
| `src/layout/tests.rs`, `src/layout/tests/canvas.rs`, `src/tests/client.rs`, `niri-config/src/canvas.rs` | gesture ops in the randomized tests, layout tests, `wl_pointer` recording in the test client, config parse tests |

### Limitations

- **Touch** at zoom ≠ 1 is activate-only (tapping focuses the window; no touch events reach it):
  smithay keeps the touch-down focus location for the whole touch sequence, so scaled
  coordinates cannot be delivered. Touch at zoom 1 is unchanged.
- **Pointer constraints** (lock/confine) are not activated on windows drawn scaled. A
  constraint that was already active when the zoom changed keeps working, with confinement
  regions checked against unscaled motion.
- **Tablet** tools get scaled coordinates (their focus is recomputed per event); not tested on
  hardware.
- The interactive-move tile animates its size (canvas-zoom animation) when it crosses between
  workspaces with different zooms; popups of the moved window are positioned for the unscaled
  window.
- Pinch zoom needs 3+ fingers, Mod, or the empty plane, to keep two-finger pinches for apps.
- `if-canvas` checks the focused workspace, also for pointer binds.
- Runtime-tested in the nested session (winit backend, virtual pointer/keyboard) with foot:
  clicks, typing, scroll, drag-selection at 0.62 and Mod+MMB / Mod+LMB pan, Mod+RMB resize,
  Mod+LMB move, Mod+wheel zoom at cursor, `if-canvas` fall-through, focus-follows-mouse. The
  glide was only covered by layout tests (the nested config has animations off); touchpad
  gestures were not tested on hardware.

## Decorations: title strips, focus ring gap, canvas grid and regions

Compositor-drawn window chrome and canvas plane decorations for the ashd desktop design
(`docs/design/pages/desk-05-*`, `sys-04-*`). Everything is **off by default**: without the
options below, tiles, focus rings and canvas workspaces render exactly like before (no strip,
gap 0, no grid, no regions, no extra render elements on strip workspaces).

### Config reference

```kdl
layout {
    // Title strip above every window. Off unless this block is present (`off` inside turns it
    // off again, e.g. in a per-output or per-workspace layout override).
    title-bar {
        height 28                 // logical px, includes the bottom line
        font "JetBrains Mono 11"  // Pango font description; the size is in logical px
        padding 12                // left/right padding, also the title/subtitle gap
        background-color "#1B1B19"
        text-color "#DAD7CF"      // window title, left, ellipsized
        muted-color "#96938B"     // subtitle (app id), right, at most half the width
        line-color "#2A2A27"      // bottom line
        line-width 1              // 0 hides the line
    }

    focus-ring {
        gap 4                     // space between the window and the ring (default 0)
        // How focus is shown on canvas workspaces:
        //   "ring"   (default) same ring as on strip workspaces,
        //   "border" no ring; the window border takes the ring's active colour/gradient,
        //   "off"    no ring.
        canvas-style "border"
    }

    canvas {
        grid "lines"              // "lines", "dots" or "off" (default)
        grid-spacing 80           // plane px between lines / dots
        grid-color "#161615"
        grid-line-width 1         // line width, or dot diameter for "dots" (min 2 physical px)
        background-color "#111110" // plane fill under the grid (opaque: hides the backdrop)
        region-color "#2A2A27"    // dashed region outlines
        region-label-color "#96938B"
        region-font "JetBrains Mono 16" // caps label, size in plane px
        region "dots" x=740 y=320 w=1740 h=1210 // plane coordinates
    }
}

window-rule {
    match app-id="firefox"
    title-bar false               // apps that draw their own header; `true` forces a strip
}
```

`title-bar`, `focus-ring` and `canvas` are layout options: they merge per output and per named
workspace (`workspace "dots" { layout { canvas { region ... } } }`). Regions of a more specific
section replace the less specific ones; a later `region` with the same name replaces an earlier
one. `gap` and `canvas-style` are also accepted in window-rule `focus-ring {}` blocks.

Actions (`niri msg action …`, binds), acting on the focused workspace; appended at the end of
both `Action` enums:

| Bind action | IPC action | Notes |
| --- | --- | --- |
| `canvas-add-region "name" X Y W H` | `CanvasAddRegion { name, x, y, w, h }` | adds, or replaces by name (config regions too) |
| `canvas-remove-region "name"` | `CanvasRemoveRegion { name }` | also hides a config region until the next restart |

Regions are not exposed in IPC state yet (follow-up for the IPC work:
`Workspace::canvas_regions()` returns the effective list).

### Recommended config (Ash), both modes

The design wants a 1 px line-coloured frame on every window, a 1 px accent ring 4 px outside
the focused window in strip mode, and the window's own frame turning accent on canvases:

```kdl
layout {
    gaps 12
    background-color "#111110"
    shadow { off; }
    border {
        width 1
        active-color "#2A2A27"
        inactive-color "#2A2A27"
    }
    focus-ring {
        width 1
        gap 4
        active-color "#E0A458"
        inactive-color "#2A2A27"
        canvas-style "border"
    }
    title-bar {
        height 28
        font "JetBrains Mono 11"
        padding 12
        background-color "#1B1B19"
        text-color "#DAD7CF"
        muted-color "#96938B"
        line-color "#2A2A27"
    }
    canvas {
        grid "lines"            // dot themes: grid "dots"; grid-spacing 40; grid-color <line>; grid-line-width 2
        grid-spacing 80
        grid-color "#161615"
        grid-line-width 1
        background-color "#111110"
        region-color "#2A2A27"
        region-label-color "#96938B"
        region-font "JetBrains Mono 16"
    }
}
```

A canvas-only setup without `canvas-style` works too: `border { width 1; active-color
"#E0A458"; inactive-color "#2A2A27"; }` with `focus-ring { off; }` gives the "own border turns
accent" look everywhere. Theme switching: put the block above in an included KDL file that
the shell rewrites; niri reloads it and every colour (strip, text, ring, border, grid,
regions) updates live (text textures are keyed by their colours and re-rendered).

### Behaviour

- **Geometry**: tile = border + strip + window + border (vertically). Every tile ↔ window
  conversion accounts for the strip: `tile_size`, `tile_expected_or_current_size`,
  `window_loc`, `request_tile_size`, `tile/window_height_for_*`, min/max size, the resize
  animation start size, and new-window sizes in the scrolling and floating spaces. Fullscreen
  and maximized-to-edges tiles have no strip (it shrinks away with the expand animation);
  `maximize-column` keeps it. Floating and canvas windows have it; in tabbed columns every
  tile has its strip and only the visible tile is drawn. Heights are rounded to physical
  pixels (`28 * 1.5 = 42`, `27 * 1.5 = 40.5 → 41` physical px).
- **Rendering**: background (rounded with the window's top radius via the border shader when
  the window has one; the window content then gets square top corners), the bottom line, and
  one text texture per (title, subtitle, width, scale, font, colours), re-rendered only when
  one of those changes (title changes queue a redraw). On a canvas the text is rasterized at
  output scale × the settled zoom, so it is crisp once the zoom settles (scaled during the
  zoom animation). Blocked-out windows hide the text in screencasts. Open/close/resize/alpha
  animations and output screenshots include the strip; window-only screenshots/casts don't
  (like borders).
- **Input**: the strip is part of the tile for hit-testing (`HitType::TitleBar`, kept through
  canvas zoom and the overview downgrade). Left press activates and starts a move grab
  (dragging moves the window like Mod+drag, keeping the grab point on the strip; a click without
  drag just activates); a double click toggles `maximize-column` in strip mode, and on a canvas
  zooms to 100% centred on the window, or fits all windows when already at 100%. Other buttons
  do nothing (they don't activate the window either). Mod+RMB resize edges are computed on the
  whole tile as before, so Mod+RMB on the strip resizes from the top edge.
- **Focus ring gap**: the ring is drawn around the tile grown by `gap` on every side, always as
  a border (never as a background fill, which would paint the gap), with concentric corners
  (outer radius = window radius + gap + width; square windows get `gap + width`). Gap is
  rounded to physical pixels; under canvas zoom it scales with the tile. The tab indicator of a
  tabbed column is moved out by the ring's gap and width (and gets that much more room with
  `place-within-column`), unless its own `gap` is negative.
- **Canvas grid**: one shader element (`canvas_grid.frag`) covering the workspace view under
  all windows, computed from the current canvas transform: pixel-snapped lines at least one
  physical pixel wide, or anti-aliased dots (min 2 physical px), fading out when the spacing
  drops below ~12 physical px (gone at 4). With `background-color` it is opaque. Its uniforms
  only change when the view pans or zooms, so a static canvas causes no grid damage.
- **Regions**: four dashed edge elements (same shader) plus a caps label (`+0.08em` letter
  spacing) 14/8 plane px inside the top-left corner, all scaled with the plane; culled when
  off screen.

### Files

| File | Change |
| --- | --- |
| `niri-config/src/decorations.rs` (new) | `TitleBar(Part)`, `FocusRingCanvasStyle`, `CanvasGrid`, `CanvasDecor(Part)`, `CanvasRegion`, region node parsing (`DecodePartial`), parse tests |
| `niri-config/src/appearance.rs` | `FocusRing.gap/canvas_style`, `BorderRule.gap/canvas_style`, merging keeps them |
| `niri-config/src/{layout,window_rule,lib}.rs` | `layout.title_bar`, window rule `title-bar`, module + re-exports, parse snapshot |
| `niri-config/src/canvas.rs` (input agent's) | one flattened `decor` field in `CanvasPart`/`Canvas` + merge + 2 test literals |
| `niri-config/src/binds.rs` (input agent's), `niri-ipc/src/lib.rs` (IPC agent's) | `CanvasAddRegion`, `CanvasRemoveRegion` appended + conversion |
| `src/layout/title_bar.rs` (new) | strip state, render elements, text texture cache, `title_bar_height_for` |
| `src/layout/canvas_grid.rs` (new) | grid/edge shader element, `CanvasDecorations`, labels, `Layout::canvas_add/remove_region` |
| `src/layout/workspace/canvas_decor.rs` (new) | `Workspace` hooks: update/render decorations, region API |
| `src/render_helpers/shaders/canvas_grid.frag` (new), `shaders/mod.rs` | shader + `ProgramType::CanvasGrid` |
| `src/layout/tile.rs` | strip geometry, rendering, hit-testing, canvas focus style, ring gap rounding |
| `src/layout/focus_ring.rs` | gap |
| `src/layout/{scrolling,floating}.rs` | new-window heights minus the strip; column resizes on strip changes; `FloatingSpace::options()` no longer test-only |
| `src/layout/workspace.rs`, `workspace/canvas_ext.rs`, `canvas.rs` | `mod canvas_decor`, render element variant, update/render/shader hooks; canvas tiles get `Options::canvas_tile_zoom`; `WorkspaceCanvas.decor` |
| `src/layout/mod.rs` (input agent's) | `mod title_bar/canvas_grid`, `LayoutElement::title_bar_text()` (default `None`), `HitType::TitleBar`, `Options::canvas_tile_zoom` |
| `src/input/title_bar_click.rs`, `src/input/decor_actions.rs` (new), `src/input/mod.rs` | title bar press/drag/double click, region actions |
| `src/window/{mapped,mod}.rs`, `src/handlers/xdg_shell.rs`, `src/layout/insert_hint_element.rs` | title text, rule, double-click time, redraw on title change, literal fix |
| `src/layout/tests/decorations.rs` (new), `src/layout/tests.rs` | geometry/hit/canvas/region tests; title bar, ring gap and canvas style in the randomized configs |

### Limitations

- Pointer interaction with the strip was verified in the nested session with a virtual pointer
  and keyboard (see "Fork polish" below) and is covered by client-level tests.
- During a fullscreen/maximize animation the strip fades out at full height above the window
  instead of shrinking.
- Strip text is not re-rasterized for the overview zoom (scaled texture).
- `canvas-remove-region` of a config region lasts until niri restarts; regions are not in IPC
  state yet; region labels are not hit-testable.
- New-window size presets subtract the unrounded strip height (like niri does for borders),
  so at fractional scales a preset can be off by under one physical pixel.

## Fork polish: indices, focus, quiet screenshots, work area, struts, strip input

Fixes for rough edges reported by the shell and config authors. Everything that changes
behaviour is opt-in, except the workspace indices with hidden workspaces (no change without
hidden workspaces), the per-side `struts` merge, the focus fixes and the cosmetic fixes.

### Workspace indices

With hidden workspaces, index references count the *visible* workspaces only:

- `focus-workspace N`, `move-window-to-workspace N`, `move-column-to-workspace N`,
  `move-workspace-to-index N` (both the target index and `--reference N`), the workspace reference
  of `move-workspace-to-monitor`, `set-workspace-name --workspace N`, `unset-workspace-name N`: N
  is 1…n over the visible
  workspaces of the active monitor (of the window's monitor for
  `move-window-to-workspace --window-id`). Indices past the end still clamp to the last
  workspace like upstream, unless `create-workspaces-by-index` is on (see "Workspaces by
  index" below).
- IPC `Workspace.idx`: the same visual index; **0 for hidden workspaces** (address them by
  name or id). `niri msg workspaces` lists hidden workspaces last, with `-` as index.
- ext-workspace: hidden workspaces are not announced; coordinates/default names are visual.
- Switch animations, gestures, the hot corner and the overview already used visual indices.

So the NixOS config binds `Super+N` to `focus-workspace N` again (drop the `N+1` workaround),
on every monitor.

Code: `Layout::resolve_workspace_index`, `Layout::ipc_workspace_idx`,
`scratch::{visual_ws_idx, real_ws_idx}` (`src/layout/scratch.rs`),
`Niri::find_output_and_workspace_index_for` (`src/niri.rs`). The layout keeps working with real
indices; conversion happens where references are resolved.

### On-demand layer focus

A layer surface with on-demand keyboard interactivity keeps the keyboard after it was clicked.
Explicit window focus now takes it back, like upstream's directional and workspace focus
actions already did: `focus-window`, `focus-window-previous`, `unhide-window`, the
recent-windows switcher (all through `State::focus_window()`), `focus-floating`,
`focus-tiling`, `switch-focus-between-floating-and-tiling`, and any action after which the
focused workspace is a different one (e.g. `move-window-to-workspace` with focus). xdg-activation,
foreign-toplevel activation and focus-follows-mouse into a window already cleared it (now covered
by tests, including FFM back into the window that kept the layout focus). Clicks keep upstream
behaviour; plain pointer motion without focus-follows-mouse leaves the layer focus alone.
Code: `src/input/layer_focus_hook.rs`; tests: `src/tests/ashd_focus.rs`.

### Quiet screenshots

| IPC action | New fields (appended, `#[serde(default = true)]`) | CLI | bind property |
| --- | --- | --- | --- |
| `Screenshot { show_pointer, path, .. }` | `copy_to_clipboard: bool`, `notify: bool` | `--copy-to-clipboard <bool>`, `--notify <bool>` | `copy-to-clipboard=false`, `notify=false` |
| `ScreenshotScreen { write_to_disk, show_pointer, path, .. }` | same | same | same |
| `ScreenshotWindow { id, write_to_disk, show_pointer, path, .. }` | same | same | same |

`copy_to_clipboard: false` skips setting the clipboard selection. `notify: false` skips niri's
"Screenshot captured" desktop notification (the `org.freedesktop.Notifications.Notify` D-Bus call
in `utils::show_screenshot_notification`, the only user-visible notification); the
`ScreenshotCaptured` IPC event is still sent. The CLI flags follow niri's convention for
`--write-to-disk` (explicit boolean values). For the interactive screenshot UI the choice is kept
until it is confirmed. Old requests and existing binds behave as before.

```sh
niri msg action screenshot-screen --write-to-disk true --show-pointer false \
    --path /run/user/1000/ashd/still.png --copy-to-clipboard false --notify false
```
`{"Action":{"ScreenshotScreen":{"write_to_disk":true,"show_pointer":false,"path":"/run/user/1000/ashd/still.png","copy_to_clipboard":false,"notify":false}}}`

### Work area outline and clip

```kdl
layout {
    work-area {
        outline-width 1          // 0 (default): no outline
        outline-color "#2A2A27"
        corner-radius 12         // outline and clip
        clip true                // default false
    }
}
```

Off by default; a layout option, so it merges per output and per named workspace. The working
area is the output minus layer-shell exclusive zones **minus the struts** (floating themes inset
the main area with `struts`).

- `clip true`: strip tiles (with title strips, borders, focus rings) and the canvas plane
  (windows, pinned windows, grid, background, regions and labels) are cropped to the working
  area, per workspace in workspace-local coordinates, so the clip follows workspace switch
  animations and the overview zoom. Not clipped: floating windows on strip workspaces, windows
  moving between workspaces, the interactive-move tile, and fullscreen or maximized-to-edges
  windows — while one of those is in view the workspace has no clip and no outline.
  In the overview the area of a strip is wider ("Long strips and the working area").
- `corner-radius`: content is cropped to the rectangle (smithay `CropRenderElement`); each
  corner square then gets a mask in the layout `background-color` outside the rounded corner
  (border shader). With a wallpaper (background layer surface) these few corner pixels show the
  background colour instead of the wallpaper.
- `outline-width`/`outline-color`: drawn along the inside of the working area above the
  content, like a border-style focus ring (4 edges + 4 corner pieces).

Why no offscreen pass: an offscreen render of the workspace would allow an exact rounded clip
over any background, but it costs a full extra pass over the workspace every frame it changes.
Cropping adds no pass, keeps per-element damage, and the outline/masks are static elements that
only change with the working area or the config, so a static workspace gets no extra damage.
The grid and region-outline shaders compute their pattern from the element size, so on a
clipped canvas they are laid out inside the clip instead of being cropped.

Code: `src/layout/work_area.rs` (`WorkAreaDecor`, `WorkAreaRenderElement`),
`src/layout/workspace/work_area_ext.rs`, `Monitor::render_workspaces` (per-element crop),
`CanvasDecorations::update_render_elements(.., clip)`, `ScrollingSpace::working_area()`,
config `niri-config/src/decorations.rs` (`WorkArea`, `WorkAreaPart`). Tests:
`src/layout/tests/work_area.rs`, randomized configs (`arbitrary_work_area`,
`Op::UpdateRenderElements`).

### Struts merge per side

`layout { struts { … } }` merges per side: a later `struts {}` block — in an included file, or in
a per-output / per-workspace `layout {}` override — only overrides the sides it names. A theme
fragment can set `struts { top 58; }` and keep the host's `left`. (Upstream replaced the whole
block; a single `struts {}` block parses as before.) Config type: `LayoutPart.struts:
Option<StrutsPart>` with `Option` sides; `Layout.struts: Struts` is unchanged.

### Title strip pointer behaviour (verified)

Verified in the nested session with a virtual pointer and keyboard (`zwlr_virtual_pointer_v1`,
`zwp_virtual_keyboard_v1`; Mod = Alt nested):

| Check | Result |
| --- | --- |
| press on the strip of an unfocused window | activates it |
| strip of an unfocused tile of a stacked column | activates that tile |
| drag in strip mode | interactive move like Mod+drag (dropped into another column) |
| drag on a canvas at 0.62 and 0.4 | moves on the plane by exactly pointer delta / zoom |
| double click, strip mode | toggles `maximize-column` (width 1896 ↔ 751) |
| double click, canvas | 0.62 → 100% centred on the window; at 100% → fit |
| right click | nothing (**fixed**: it used to activate the window) |
| Mod+RMB on the strip | resize from the top edge wins over the strip |

Fixed as well: a drag that started on the strip made the window jump up by the distance between
the pointer and the window top (the interactive-move grab point was clamped into the window);
tiles with a strip now keep the grab point on the strip. Tests: `src/tests/title_bar_input.rs`.

### Canvas cosmetics

- The tab indicator no longer sits inside the focus ring gap (see "Focus ring gap").
- Closing windows stay on their plane position while the view pans.
- Moving a canvas window to another workspace animates from where it was drawn.
- The interactive-move tile animates between the zooms of the workspaces under the pointer
  (`AnimatedZoom` in `src/layout/canvas.rs`, canvas-zoom animation config).
- Window-rule border / focus-ring widths are compensated under zoom like the layout ones.

### Hot path

Nested session (debug build, winit inside headless sway, 1920x1080), 12 foot windows, title
strips, borders, ring gap, line grid with background, one region, `work-area` clip on; CPU time
of the niri process over 10 s of continuous Mod+MMB dragging (a virtual pointer moving every
8 ms):

| Scenario | niri CPU |
| --- | --- |
| idle | 0% |
| strip workspace, view-offset scroll | 35–40% of one core |
| canvas at 0.62 (all 12 windows visible), pan | 37% |
| canvas zoom in/out animations, back to back | 35% |

niri has no frame-timing output without tracy, so CPU time is the measure; canvas panning costs
the same as strip scrolling. Strip text is rasterized only for the settled zoom (tiles see
`canvas_tile_zoom` = the settled zoom; during a zoom animation the texture is scaled), checked by
a test. Fixed waste: every rendered strip built its text cache key (three `String`s) per frame.

### IPC changes (for the vendored niri-ipc)

- `Workspace.idx`: semantics only — visual index among visible workspaces, `0` for hidden
  workspaces (doc comment updated; no type change).
- `Action::Screenshot`, `Action::ScreenshotScreen`, `Action::ScreenshotWindow`: appended fields
  `copy_to_clipboard: bool` and `notify: bool`, both `#[serde(default = "default_true")]`, clap
  `--copy-to-clipboard <bool>` / `--notify <bool>` (default true).
- No new requests, responses or events.

### Recommended config (Ash, floating theme)

```kdl
layout {
    gaps 12
    background-color "#111110"
    // Host part (main config); the theme fragment may add `struts { top 58; }` and keeps `left`.
    struts {
        left 64
        top 46
    }
    shadow { off; }
    border {
        width 1
        active-color "#2A2A27"
        inactive-color "#2A2A27"
    }
    focus-ring {
        width 1
        gap 4
        active-color "#E0A458"
        inactive-color "#2A2A27"
        canvas-style "border"
    }
    title-bar {
        height 28
        font "JetBrains Mono 11"
        padding 12
        background-color "#1B1B19"
        text-color "#DAD7CF"
        muted-color "#96938B"
        line-color "#2A2A27"
    }
    // Floating themes only (separate rounded boxes with a gap):
    work-area {
        outline-width 1
        outline-color "#2A2A27"
        corner-radius 12
        clip true
    }
    canvas {
        grid "lines"
        grid-spacing 80
        grid-color "#161615"
        grid-line-width 1
        background-color "#111110"
        region-color "#2A2A27"
        region-label-color "#96938B"
        region-font "JetBrains Mono 16"
    }
}

workspace "scratch" {
    hidden
}

binds {
    Super+1 { focus-workspace 1; }          // no more `focus-workspace 2` workaround
    Super+Shift+1 { move-column-to-workspace 1; }
    Mod+WheelScrollUp   cooldown-ms=150 { if-canvas { canvas-zoom-in  at-cursor=true; focus-workspace-up;   }; }
    Mod+WheelScrollDown cooldown-ms=150 { if-canvas { canvas-zoom-out at-cursor=true; focus-workspace-down; }; }
}
```

### Files

| File | Change |
| --- | --- |
| `src/layout/work_area.rs` (new) | `WorkAreaDecor`, outline / corner masks / clip rect |
| `src/layout/workspace/work_area_ext.rs` (new) | `Workspace` hooks: update, clip classification, render |
| `src/input/layer_focus_hook.rs` (new) | `LayerFocusHook` around `do_action()` |
| `src/tests/ashd_focus.rs`, `src/tests/title_bar_input.rs`, `src/layout/tests/work_area.rs` (new) | tests |
| `src/layout/scratch.rs` | visual index helpers, `resolve_workspace_index`, `ipc_workspace_idx` |
| `src/layout/mod.rs` | `find_workspace_by_ref` / `move_workspace_to_idx` use visual indices; `mod work_area`; strip grab point; `AnimatedZoom` in `InteractiveMoveData` |
| `src/layout/monitor.rs` | per-workspace work-area crop and outline pass; move-to-workspace animation origin under zoom |
| `src/layout/canvas.rs`, `canvas_grid.rs`, `workspace/canvas_decor.rs` | `AnimatedZoom`; decorations laid out inside the clip; `WorkspaceCanvas.work_area` |
| `src/layout/floating/canvas_mode.rs`, `closing_window.rs` | closing windows follow the pan |
| `src/layout/scrolling.rs` | `working_area()`, tab indicator past the ring gap |
| `src/layout/tile.rs` | rule frame widths compensated under zoom |
| `src/layout/title_bar.rs` | allocation-free text key check |
| `src/layout/workspace.rs` | `mod work_area_ext`, `WorkArea` render element variant, update/shader hooks |
| `src/niri.rs` | `find_output_and_workspace_index_for`, `focus_window` clears on-demand focus, `ScreenshotDelivery` |
| `src/input/mod.rs`, `src/input/title_bar_click.rs` | screenshot delivery, by-id index resolution, hook, strip button filter |
| `src/ipc/{server,client}.rs`, `src/protocols/ext_workspace.rs`, `src/cli.rs` | visual `idx`, listing, ext-workspace, CLI test |
| `niri-ipc/src/lib.rs` | screenshot fields, `idx` docs |
| `niri-config/src/{binds,decorations,layout,lib}.rs` | screenshot bind properties, `WorkArea`, `StrutsPart`, tests, parse snapshot |

## Zoom feel and zoom-out quality

### Continuous Mod+scroll zoom

Mod+scroll over a canvas workspace is handled natively in `on_pointer_axis` (before the wheel
binds): the zoom changes by `wheel-zoom-factor` (default 1.2) per wheel notch, proportionally
to the scroll distance, with no cooldown and no step list:

- wheel: `v120 / 120` notches, so high-resolution wheels zoom by fractions of a notch (without
  `v120`, the scroll amount / 15); touchpad two-finger scroll: 50 scroll units per notch;
  continuous sources (e.g. on-button scrolling): amount / 15. Scrolling up zooms in.
- the factor multiplies the *target* zoom, so notches that arrive while the view is still
  animating accumulate; the result is clamped to the `zoom-steps` range (the zoom limits);
- the plane point *currently* drawn under the cursor stays under it for the whole animation;
- the `canvas-wheel-zoom` animation (default spring 1.0 / 1200 / 0.0001, about twice as stiff
  as `canvas-zoom`) is retargeted on every notch and keeps its velocity (see below).

It applies only with exactly the Mod modifier (Mod+Shift+wheel etc. stay with the binds), only
over a canvas workspace, and not in the overview, the recent-windows switcher, the screenshot
UI, on the lock screen or over a top/overlay layer surface. Everywhere else (strip workspaces in
particular) the event goes to the wheel binds as before. `wheel-zoom-factor 1` turns it off.

**Velocity carry-over** (all canvas zoom animations): when a zoom animation is retargeted
(wheel notches, a held `canvas-zoom-in` key, a fit during a zoom), the new spring starts with
the old one's current velocity if it points towards the new target, capped at
`sqrt(stiffness) × |distance|` so that a spring with damping ratio ≥ 1 never overshoots the
target (and therefore never the zoom limits). Reversing the direction starts from rest.

**Keyboard steps**: `canvas-zoom-in/out` step from the target zoom (so a held key accumulates)
and now skip steps closer than 4% to the current zoom (after a wheel zoom to 0.74 the next step
up is not 0.75). The ashd config uses fewer, larger steps (`0.4 0.55 0.75 1.0`).

### Zoom-out quality: supersampled minification

Cause of the "low resolution" look: canvas windows are drawn through a `RescaleRenderElement`,
i.e. the GLES renderer samples the full-size client buffer with plain bilinear filtering and no
mipmaps. At zoom `z` one output pixel covers `1/z` texels per axis but bilinear filtering reads
only 2×2 of them, so below ~0.6 most texels are skipped: glyph strokes drop out, letters turn
blocky, and the result shimmers while panning. Title strips and region labels were already
rasterized at the settled zoom (they are crisp, just small); no offscreen pass is involved.

Fix (`src/render_helpers/minify.rs`, `shaders/minify*.frag`): canvas render elements are
wrapped in `MinifyRenderElement` (new type of the `WorkspaceRenderElement::Canvas` variant).
For every texture it draws with more than 1.25 texels per output pixel (`k`, from the element's
`src`/`dst` area ratio, so buffer scale, viewporter and 90° transforms count), it overrides the
texture shader with one that averages `ceil(k)²` bilinear taps (2..8 per axis) spread over the
pixel's footprint, taken from `dFdx/dFdy` of the texture coordinates
(`GL_OES_standard_derivatives`). Clipped surfaces (rounded corners, `clip-to-geometry`) get the
same through a minifying variant of `clipped_surface.frag` (`minify::clipped_program`, called
from `ClippedSurfaceRenderElement::draw`). Windows at zoom ≥ 0.8, strip workspaces and zoom 1
draw exactly as before (pixel-identical screenshots at 100%). If the shaders fail to compile
the old bilinear path is used. `smooth-zoom-out false` turns it off.

Cost: one pass, no offscreen buffers, no extra memory, no CPU work. Texture reads per window
≈ `ceil(1/z)² · z²` × its area at 100%: 1.54× at 0.62, 1.0× at 0.5, 1.44× at 0.4, 1.0× at 0.25
(the covered area shrinks as fast as the taps grow). Ten 800×600 windows cost at most ~7.4 M
bilinear fetches per fully redrawn frame, ~1.3 G/s at 180 Hz — around 1% of the texture rate of
a current desktop AMD GPU; static canvases are not redrawn (damage is unchanged).

The interactive-move tile uses the same filter while it is drawn at a canvas zoom below 1
(`render_interactive_move_for_output` wraps it; the `RescaledTile` output element variant in
`src/niri.rs` is a `MinifyRenderElement` now), so a window does not change sharpness when it is
grabbed. Not covered: strip windows in the vertical overview (upstream behaviour, bilinear); the ones
in the overview in rows are.

### Files

| File | Change |
| --- | --- |
| `src/render_helpers/minify.rs` (new) | `MinifyRenderElement`, `minify_taps`, `clipped_program`, shader compilation, tests |
| `src/render_helpers/shaders/minify.frag`, `minify_texture.frag` (new) | supersampling function, default texture shader with it |
| `src/render_helpers/{mod,shaders/mod}.rs` | `mod minify`; `Shaders.minify` |
| `src/render_helpers/clipped_surface.rs` | `draw` picks the minifying variant via `minify::clipped_program` (2 × 3 lines) |
| `src/layout/workspace.rs` | `Canvas` variant wraps `MinifyRenderElement` |
| `src/layout/workspace/canvas_ext.rs` | `canvas_zoom_by`, `canvas_animate_to_with`, minify wrapper in `render_canvas`, `render_canvas_labels` |
| `src/layout/canvas.rs` | velocity carry-over, `carried_zoom_velocity`, `scroll_zoom_factor`, `zoom_by_target`, step skipping, `Layout::canvas_zoom_by_at`, tests |
| `src/input/canvas_actions.rs`, `src/input/mod.rs` | `State::canvas_scroll_zoom`, called first in `on_pointer_axis` |
| `niri-config/src/{canvas,animations,lib}.rs` | `wheel-zoom-factor`, `smooth-zoom-out`, `title-labels*`, `canvas-wheel-zoom`, parse tests, snapshot |
| `src/tests/canvas_input.rs` | Mod+wheel client tests |
| `src/layout/title_bar.rs` | canvas title labels: `LabelStyle`, `label_element`, `LabelCache`, `render_label`, tests |
| `src/layout/tile.rs` | tiles on a canvas keep their title text for labels (2 lines) |
| `src/layout/mod.rs`, `src/niri.rs` | moved tile wrapped in `MinifyRenderElement`; `RescaledTile` variant type |

No IPC changes.

### Canvas title labels

With proper filtering, 9–11 px terminal text is readable down to about 0.4 and becomes grey
texture below; the scaled title strips have 4–7 px text there. So below `title-labels-below`
(default 0.7) every canvas window gets a **title label** at a constant on-screen size:

- the window title (the app id if there is none), `title-labels-size` (default 12) logical px
  in the `title-bar` font family, `title-bar` `text-color` on `title-bar` `background-color`,
  padded 6/2 px; the focused window's label uses the `focus-ring` `active-color` (the accent);
- bottom-left corner 4 px above the tile's top-left corner, ellipsized to the tile's on-screen
  width, none for tiles narrower than 24 px on screen; the scaled title strip stays underneath;
- inside the working area: where there is no room above the window it is in the window's top-left
  corner, 4 px from both edges (a strip that becomes a canvas has its windows one gap below the
  edge). It leaves the screen at the top with its window. At the left edge it stays in sight
  while the window reaches in, at the right edge it gets shorter (`place_label`);
- opacity `clamp((title-labels-below − zoom) / 0.1, 0, 1)` of the *current* zoom, so labels fade
  in and out across the threshold during animations, pinches and wheel zooms (no popping);
- not hit-tested (input goes to whatever is under the label); drawn above all canvas windows as
  a `CanvasDecor` element, so the work-area clip applies; hidden for windows blocked out from
  the capture target; not drawn for fullscreen/maximized windows or the interactive-move tile.

Rasterization: each tile's `TitleBar` keeps an MRU cache of 6 label textures keyed by (text,
font, size, colours, output scale, width bucket). Width buckets are `24 · 1.25ⁿ` physical px
(the largest that fits), so a zoom animation from 0.7 to 0.4 crosses at most 3 buckets and
rasterizes at most 4 labels per window once; going back and forth, a settled zoom and panning
rasterize nothing (unit test `zoom_animation_does_not_rasterize_per_frame`). The per-frame path
compares the key without allocating. Labels need the title on canvases even without title
strips, so tiles on a canvas read their title every frame like tiles with strips already did.
`title-labels false` turns them off.

## Workspaces by index

Opt-in layout option (off by default, so upstream behaviour and upstream tests are unchanged):

```kdl
layout {
    create-workspaces-by-index
}
```

Upstream keeps exactly one empty workspace at the end of each monitor and removes every other
empty unnamed workspace, so `focus-workspace 5` with two workspaces lands on the third (empty)
one. With the option:

- `focus-workspace N` (also with `workspace-auto-back-and-forth`), `move-window-to-workspace N`
  (also `--window-id`, counted on the window's monitor) and `move-column-to-workspace N` with N
  past the last workspace first append empty workspaces up to index N, then go / move there. N
  counts the visible workspaces like every index reference in the fork (the hidden scratchpad
  is skipped). A move with nothing to move creates nothing.
- An empty unnamed workspace survives while a workspace *after* it is in use: has windows, is
  named (and visible), or is the active workspace of the monitor. Only the trailing empty
  workspaces are removed, back to the single empty workspace niri always keeps at the end. If
  there is nothing but empty ones, the first of them is the one that stays (unless its mode or layout is
  not the default), so an emptied workspace in sight in the overview does not blink.
  Closing the last window of the highest workspace (while another one is focused), or leaving
  a high empty workspace, trims back to the last used one.
- Hidden workspaces are named, so they are never removed; they don't count as "in use" either,
  so they don't keep the empty workspaces before them alive.
- Workspace numbers therefore don't shift: closing every window of workspace 2 while workspace
  3 has windows leaves workspace 2 empty in place.
- Name-, id- and up/down references, `move-workspace-to-index N` and output moves are unchanged
  (they still clamp). When a monitor is removed, its empty workspaces are dropped like upstream
  (only workspaces with windows or a name move to another monitor).
- With `empty-workspace-above-first`, index 1 is the empty workspace above (as without the
  option) and the "1 or 3+ workspaces" rule holds: on an all-empty monitor (a single workspace)
  `focus-workspace 2` gives an empty one above, workspace 2 and an empty one at the end, which
  is the upstream shape once a window opens on it; leaving it goes back to the single
  workspace. Moving a window to index 1 inserts a new empty workspace above, so every number
  shifts by one, like upstream. Turning `empty-workspace-above-first` on or off at runtime
  shifts the numbers by one, like upstream.
- A layout option like `empty-workspace-above-first`: it merges per output
  (`output { layout { … } }`) and is rejected in `workspace "x" { layout { … } }`. Turning it
  off at runtime removes the empty workspaces in the middle right away (after a running
  workspace switch).

IPC: no type changes. The `Workspaces` list / `WorkspacesChanged` simply contain empty
workspaces in the middle now (`active_window_id: null`); `idx` stays the visual index.

Code: `src/layout/ws_by_index.rs` (`Monitor::ensure_workspace_for_index`,
`ensure_workspace_for_move`, `clean_up_workspaces_by_index`, `by_index_trim_start`,
invariants). Upstream files: `src/layout/monitor.rs` (`clean_up_workspaces` dispatches to the
by-index variant; `switch_workspace`, `switch_workspace_auto_back_and_forth`,
`move_to_workspace`, `move_column_to_workspace` create the target first; `update_config`
cleans up when the option changes; `verify_invariants` checks the relaxed rule when the option
is on), `src/layout/mod.rs` (`mod ws_by_index`; `remove_window` runs the by-index clean-up
instead of removing the emptied workspace), `niri-config/src/{layout,workspace,lib}.rs`
(option, per-workspace rejection, parse test, parse snapshot). Tests:
`src/layout/tests/ws_by_index.rs` (focused tests and `WsIndexOp`, index references resolved
like the input code; `above_first_*`: the combination with `empty-workspace-above-first`, with
the hidden scratchpad, a fullscreen workspace, per output and toggled at runtime),
`src/layout/tests.rs` (`Op::WsIndex`, the option in `arbitrary_layout_part`, so it is
randomized for the layout, per output and through
`Op::UpdateConfig`; an `UpdateConfig` turning it on and `WsIndex(Focus(4))` in both exhaustive
op lists).

## Recent-windows switcher (no code change)

Checked for the report "quick Super+Tab does nothing": a quick tap (key events well inside the
150 ms open delay and the 750 ms focus debounce) switches to the previous window, repeated taps
toggle between the two most recent windows, and holding Mod while tapping Tab walks the list,
on strip and canvas workspaces (`src/tests/ashd_mru.rs`, also checked in the nested session
with a virtual keyboard). The debounce does not lose quick back-and-forth: opening the switcher
commits the pending focus first (`mru_apply_keyboard_commit`). What does break quick taps is
upstream's sticky scope: W / O / S pressed while the switcher is open (e.g. Super+W with Super
still held) set the scope for every later open by a bind without `scope=`; on a workspace with
one window a quick Super+Tab then has nothing to switch to. Configs should give the binds an
explicit `scope="all"` (the ashd NixOS config does); the test shows both behaviours.


## Columns that share the screen

Opt-in layout option (off by default, and then nothing here applies):

```kdl
layout {
    share-width-up-to 2      // 0 is off, which is the default; up to 255
}
```

While a strip has at most this many columns (N) they are of one width and fill the working area together: one
is full, two are halves. With more of them each has a N-th, and the strip scrolls as always. A regular layout
option, so it merges per output and per named workspace. `default-column-width` counts only where columns do
not share. Module docs: `src/layout/scrolling/share_width.rs`.

- **A new window** is asked for its share before it is there, counted with the columns of the workspace that it
  is going to open on. The others are asked for theirs when it is there, and go there with `window-resize`.
- **Fewer columns** share again: after a close, a move elsewhere, a consume into another column, the start of
  a drag with the pointer.
- **Full** is what `proportion 1.0` is, with gaps and struts. The window is not maximized and is not told so.
- **A chosen width stays**, and the column still counts: preset switches, `set-column-width`,
  `set-window-width`, a dragged edge, `expand-column-to-available-width`, and `default-column-width` in a
  window rule (an empty one too). It stays with a window that is alone in its column on other workspaces and
  outputs, in fullscreen and on a canvas. Only a new window shares again, or one that left a column of several.
- **`maximize-column`** and the `open-maximized` rule are for the time being: the rule leaves the column alone, and
  after it is toggled off it shares, in the width for the columns that there are then, or has its chosen width
  back. The same goes for fullscreen and `maximize-window-to-edges`. They count as columns.
- **Columns of several windows**, tabbed ones as well, are one column. A window that leaves such a column shares,
  whatever the width of that column was: nobody chose one for the new column.
- **`min-width` and `max-width`** come first, of clients and of rules, as for any proportion. Columns that do not
  fit on the screen because of it scroll.
- **Floating windows** are not columns. One that shared and becomes floating is not wider than
  `default-column-width`, however wide its share was; back in the strip it shares.
- **Canvas**: windows have the sizes that they always have there. A strip that comes back from it has its chosen
  widths, and the other columns share for how many there are now.
- **`fullscreen-workspaces`**: a window that goes fullscreen leaves its workspace, so the others there share
  again, and once more when it comes back.
- Hidden workspaces share like all others; a window that comes out of one shares where it goes to. The overview,
  in rows or not, shows the widths that there are.
- A changed config applies at once. Turned off, columns keep the width they have.

### The view

A strip that fits on the screen is shown whole, from the left gap on, also after a column went from its middle or
its start; a swipe only changes the focus then. This goes before `center-focused-column "always"` for up to N columns;
with more of them it centers as always. `"never"` and `"on-overflow"` show any strip whole that fits.
`always-center-single-column` still centers a single column with a chosen width. `center-column` works until
something else moves the view.

Clients need a moment to take a new width, and some never do. **A new column does not wait for them**: from its
first frame it stands where it is going to stay, in its own width. A window beside it that still has to shrink
stays at its left edge and reaches under the new one until it answers. So columns stand by the widths that their
windows were asked for (`Column::placed_width`), and whatever still has to shrink is behind all other columns,
also behind a new one without the focus, for the pointer as well. With three or more to a screen the ones between go to their
places right away. If a window takes another width than it was asked for, it gets the room for it then.

When a column goes, the others cannot grow before their clients answer. If the first of two is closed while the other one
has the focus, that one grows to the left and its right edge does not move; the view waits for it, for 300 ms at
most. If the focused one is closed, the other one goes to the left gap at once and grows when it answers. Until
then there is empty background in either case.

### Limitations

- Two windows that start at the same moment are both asked for the share of the first one; one is resized right after it
  opened. The same goes for a child of a window on a workspace that is not shown.
- A window dragged with the pointer and made floating on the way keeps the width that it has.
- There is no action that makes a column with a chosen width share again.

### Files

| File | Change |
| --- | --- |
| `src/layout/scrolling/share_width.rs` (new) | widths, places of the columns, whether a strip is shown whole |
| `src/layout/workspace/share_width_ext.rs` (new) | the size of a window that becomes floating |
| `src/layout/scrolling.rs` | `Column::shares_width`; calls where columns come, go and are resized; where the view goes |
| `src/layout/scrolling/strip_snapshot.rs`, `src/layout/workspace/canvas_ext.rs` | canvas and back: no sharing in between |
| `src/layout/tile.rs` | `keeps_width`: goes with a window from strip to strip |
| `src/layout/{workspace,fullscreen_ws}.rs`, `src/handlers/xdg_shell.rs` | the width of a new window |
| `niri-config/src/{layout,workspace,lib}.rs` | the option, parse test, parse snapshot |
| `src/layout/tests/share_width.rs`, `src/tests/ashd_share_width.rs` (new), `src/layout/tests.rs` | tests (`cargo test share_width`); the option in the randomized tests |

## Fullscreen workspaces

Opt-in layout option (off by default; merges per output, rejected per workspace):

```kdl
layout {
    fullscreen-workspaces
}
```

A really fullscreen window (`fullscreen-window`, a client request, a window that maps
fullscreen; not windowed fullscreen, not `maximize-column`) moves to a workspace of its own,
inserted right after the one it was on (its *origin*); the view follows if it was the focused
window. Module docs: `src/layout/fullscreen_ws.rs`.

- The fullscreen workspace has no number: `focus-workspace N`, `move-…-to-workspace N`,
  `move-workspace-to-index N` and IPC `idx` skip it (`Workspace::is_numbered()`, also used for
  the hidden scratchpad), and ext-workspace doesn't announce it. It is visible: rendered,
  reachable with workspace up/down, gestures and `focus-workspace` by id, and reported over IPC.
- Its origin stays even if the fullscreen window was its only window (cleanup and the
  invariants treat it as in use), so the other numbers don't shift; with
  `create-workspaces-by-index` the fullscreen workspace counts as in use as well.
- Leaving fullscreen (any way, including windowed fullscreen) moves the window back to its
  origin: a strip window as a new column right of the column that was left of it (first if it
  was first; next to the focused column if that column is gone), a window that was floating on a
  strip back to floating, a canvas window back to its plane position. The view follows if the
  fullscreen workspace was shown. If the origin is gone (closed, or moved to another monitor) it
  goes to the nearest numbered workspace before (else after) the fullscreen workspace.
- The fullscreen workspace is removed when its window leaves it (back from fullscreen, closed,
  moved elsewhere), after the switch animation if it was shown; closing the window while it is
  shown goes back to the origin. Other windows on it (a dialog of the fullscreen window, or a
  window moved there) go to the origin first.
- New windows opened while a fullscreen workspace is focused open on its origin and take the
  focus (like macOS); child windows of the fullscreen window open next to it as usual.
- A fullscreen window moved by an action (`move-window-to-workspace`, up/down, to another
  output) stays fullscreen and gets a new fullscreen workspace after the target.
- Two fullscreen windows from the same origin: the newest one is nearest to the origin.
- Only single-window columns qualify; a fullscreen tabbed column stays where it is. Fullscreen
  windows on hidden workspaces stay there.
- Fullscreen workspaces are always strips (whatever `default-workspace-mode` says).
- Turning the option off makes existing fullscreen workspaces ordinary ones.

Mechanism: `Layout::sync_fullscreen_workspaces()` reconciles the layout with the fullscreen state
of the columns; it runs right after the fullscreen actions and on every `Layout::refresh()`
(each event loop iteration), so client-side changes are picked up in the same frame. The return
placement uses `Monitor::move_to_workspace_placed()` (the upstream `move_to_workspace()` body
with a column target / plane position), so the regular move-between-workspaces animation runs
together with the workspace switch.

IPC (additive, `niri_ipc::Workspace`):

| Field | Meaning |
| --- | --- |
| `fullscreen_window_id: Option<u64>` | the fullscreen window the workspace was created for; `None` for ordinary workspaces and for one whose window has just left (removed after the switch) |
| `fullscreen_origin_id: Option<u64>` | the workspace it came from and returns to; set for every fullscreen workspace |

Both `#[serde(default)]`. Such a workspace has `idx` 0. `niri msg workspaces` lists it after its
origin with `-` and `(fullscreen: window N)`.

Files: `src/layout/fullscreen_ws.rs`, `src/layout/workspace/fullscreen_ext.rs`, tests in
`src/layout/tests/fullscreen_ws.rs` (enter/leave from strip and canvas, column position, close
while shown and while not shown, client unfullscreen on refresh, origin moved to another
output, output removed, moves by action and to another output, floating return, two windows
from one origin, new window and dialog, windowed fullscreen, with `create-workspaces-by-index`,
hidden workspace, option off) plus the option in `arbitrary_layout_part` and an `UpdateConfig`
turning it on + `Refresh` in both exhaustive op lists. Upstream files: `monitor.rs`
(`move_to_workspace` → `move_to_workspace_placed`, cleanup keeps origins and removes emptied
fullscreen workspaces, invariant), `mod.rs` (`mod fullscreen_ws`, sync after the fullscreen
actions and in `refresh`, new-window redirect, `remove_window` keeps origins), `workspace.rs`
(`fullscreen_slot` field), `scratch.rs` (numbering uses `is_numbered`), `ext_workspace.rs`,
`ipc/{server,client}.rs`, `niri-ipc/src/{lib,state}.rs`, `niri-config/src/{layout,workspace,lib}.rs`.

## Edge reveal over fullscreen windows

```kdl
edge-reveal {
    on                              // off by default
    dwell-ms 150
    left-dwell-ms 600               // optional, per edge: left-, right-, top-, bottom-dwell-ms
    hide-delay-ms 400
    namespace "^ashd-(rail|bar)$"   // optional filter
}
animations {
    edge-reveal { spring damping-ratio=1.0 stiffness=800 epsilon=0.0001; }  // default
}
```

Edge panels are top-layer layer-shell surfaces anchored to one output edge (and not to the
opposite one) with a positive exclusive zone (a rail anchored left+top+bottom → left edge; a
bar anchored left+right+bottom → bottom edge). Nothing is hard-coded about the shell; the
namespace filter is optional. Module docs: `src/edge_reveal.rs`.

- While a fullscreen window covers them, resting the pointer against an edge for `dwell-ms`
  slides that edge's panels in above the fullscreen window; they take pointer input as usual
  (hover, clicks, scroll, their popups and popup grabs work). They slide out `hide-delay-ms`
  after the pointer left them and the edge, but stay while any layer surface has the keyboard
  focus or the pointer, or a popup grab is active (a menu opened from the panel); keyboard focus
  back on the fullscreen window lets them go.
- Never triggers while the client under the pointer has an active pointer constraint (locked
  or confined pointer), while a button is held (`pointer.is_grabbed()`) or a popup grab is
  active, or while the lock screen, the screenshot UI, the window switcher or the overview is
  up. In those states the edge is just the edge.
- Dwell rather than a pressure threshold: the pointer position is clamped to the output, so a
  push past the edge only exists as relative motion, which tablets, touch and absolute
  pointers don't produce; resting at the edge works for every device, and a graze leaves before
  the dwell is over. `dwell-ms 0` reveals on contact.
- `left-dwell-ms`, `right-dwell-ms`, `top-dwell-ms` and `bottom-dwell-ms` give one edge a dwell of
  its own; without them the edge uses `dwell-ms`. For an edge where fullscreen applications have
  controls (a sidebar on the left): the pointer often stops there on its way to them, so the panel
  should wait longer. `hide-delay-ms` is the same for all edges.
- The slide is a per-edge animation (`animations { edge-reveal }`, frame-rate independent,
  honours `animations { off; }` and `slowdown`); the edge state machine is plain data
  (`EdgeTrigger`) with deadlines that wake the event loop while the pointer rests.
- The same slide replaces the pop of the panels when a fullscreen window starts or stops
  covering them (see "Smooth fullscreen transitions" below).
- Only the covered (fullscreen) situation changes anything; on other workspaces the panels are
  drawn exactly as upstream (no placement at all).

### What a client is told

A panel cannot know from its own surface that it is revealed: a hidden cursor is on no surface but still
rests at the edge, and a panel that slides in under another surface of the shell gets no event. So the
event stream says it:

```json
{"EdgeRevealChanged":{"output":"eDP-1","edges":["Bottom"]}}
```

- `edges` are all revealed edges of that output (`Left`, `Right`, `Top`, `Bottom`, in this order), empty
  if there are none. An edge is revealed while its trigger shows it over a fullscreen window and it has a
  panel.
- Sent when that changes: with the start of the slide in and with the start of the slide out, not
  when a panel has arrived.
- Panels that no fullscreen window covers are in sight without being revealed: `edges` is empty then,
  also while the overview is open. The events about workspaces, windows and the overview go out first.
- On connecting there is one event for every output, also with nothing revealed and without
  `edge-reveal { on; }`: a client that gets none has an older niri before it. A new output is told
  too; one that is disconnected only if something was revealed on it.
- `niri msg edge-reveal` (`Request::EdgeReveal`) prints the same once, `--json` as a map from output
  names to edges.

A client with an older `niri-ipc` cannot parse the event (nor `Response::EdgeReveal`, which it does not
ask for): it has to skip lines it does not know, as with every event of this fork.

Rendering: `Niri::update_edge_reveal_placements()` computes per frame where each panel is drawn
(`Placement { offset, above }`); `render_layer_normal/popups` add the offset, and above a
fullscreen window `render_revealed_edge_panels()` draws the revealed panels on top of the
monitor elements (below the overlay layer; the canvas minify / title label elements are part of
the workspace elements and stay below). Hit-testing (`contents_under`,
`is_sticky_obscured_under`) uses the same offsets; popup grabs from a revealed panel are allowed.

Tests: `src/edge_reveal.rs` (state machine: dwell, graze, leaving and hide delay, coming back,
constraint / button blocking, uncovered reset, zero dwell, dwell per edge, anchor → edge, edge touch
and slide offsets) and `src/tests/ashd_edge_reveal.rs` (client level: edge push reveals and gets the
pointer, clicking keeps it, leaving hides it; a held button blocks it; an edge's own dwell;
namespace filter; not covered is untouched; off by default; the events: once per change, at the start
of a slide, every output on connecting, and in agreement with what is drawn for a pointer that rested at
the edge before the window went fullscreen, a corner, a hidden cursor, popups, the overview).
`src/ipc/server.rs` has the event as it is sent.

## Hot corners: under an overlay, over a fullscreen window

```kdl
gestures {
    hot-corners-off-under-overlay   // both are off by default
    hot-corners-over-fullscreen
}
```

### Under an overlay

A hot corner takes the pointer from everything, also from an overlay of the shell. A screen capture of the
shell is such an overlay: the pointer that went to the corner opened the overview, and the capture was lost.
With this option hot corners do nothing while a surface of the **overlay** layer has **exclusive** keyboard
interactivity and the keyboard, on any output. The pointer goes to what is there then.

- It holds for every such surface: a launcher or a dialog of the shell too.
- In the open overview the surface must also take the pointer in the corner. A search field over the overview does
  not, so the corner closes the overview as before; a capture of the overview does.
- The corner works again as soon as the surface is gone. A pointer that is still in it has to leave it and come back.
- **A held button** is no part of the option. Upstream keeps a button that was pressed on a surface from opening
  the overview; a window or a drag and drop may open it on purpose. But the first motion in the corner after the
  release does open it: under an overlay the option holds that off as well.
- It is not in `hot-corners`, because outputs can have a block of that of their own.

### Over a fullscreen window

Upstream has no hot corners over a fullscreen window. With `hot-corners-over-fullscreen` they work there too, below
everything that is drawn over the window:

- not under a surface of the overlay layer that takes the pointer there, nor under a panel of `edge-reveal` that has
  come out: that gets the pointer. A pointer that goes straight to the corner opens the overview before the dwell of
  the edge is over, and with the overview open no edge reveals anything;
- not while the client has the pointer locked or confined (games);
- not while a button is held on the window, as anywhere;
- together with `hot-corners-off-under-overlay` not under an overlay with the keyboard for itself.

Four fingers up open the overview over a fullscreen window without any option.

### In the log

With or without the options, a pointer that comes into a hot corner writes one line at the `debug` level, and one more
if the answer changes while it is there: `hot corner at 0, 0: opened the overview`, `closed the overview` or
`ignored, ` with the reason, such as `ignored, the surface "ashd-rail" is over it`.

Files: `src/input/hot_corner_ext.rs`; `contents_under` in `src/niri.rs` and the two pointer motions in
`src/input/mod.rs` ask it. Tests: `src/tests/ashd_hot_corner.rs`.

## Smooth fullscreen transitions

Why leaving fullscreen was abrupt (checked with bursts in the nested session at `slowdown 8`):
the window's own resize is animated (upstream resize animation, the title strip shrinks with
`expanded_progress`), but niri does not draw the top layer at all while a fullscreen window is
shown above it, so the first frame of the unfullscreen (and the frame the view settles after
going fullscreen) pops the shell's rail, bar and header in or out at once. With a canvas origin
the window also jumped: it was unfullscreened into a strip floating position before it went
back onto the plane, and its zoom changed in one frame.

Now, with `edge-reveal` on, the edge panels slide out together with the switch to the
fullscreen workspace and slide back in with the switch away from it (the cover state is taken
from the switch *target*, `Monitor::edge_panels_covered()`, not from the settled view), the
window move and resize run inside the workspace switch, and canvas windows leave fullscreen as a
column of the fullscreen workspace and travel back onto the plane. Remaining pops are on the
shell side: it blanks its own bar and hides its strip header when it sees a fullscreen window
over IPC.

A canvas window used to change between the canvas zoom and 1:1 in one frame whenever it left the
plane or came back (fullscreen, maximize, toggling floating, moving to another workspace). Tiles
now carry a zoom transition (`Tile::animate_zoom_from`): they are drawn scaled by
old zoom / new zoom around their top-left (`ScaledTile` render element variants of the floating
and scrolling spaces) and the factor animates to 1 with the move animation, while the move starts
from where the tile was drawn. Hooks: `Monitor::move_to_workspace_placed` and
`Workspace::toggle_window_floating_impl`. Hit-testing uses the final size meanwhile.

## Strip ↔ canvas transition

`toggle-workspace-mode` / `set-workspace-mode` run one transition
(`animations { canvas-mode-switch { duration-ms 280; curve "ease-out-cubic"; } }`, the default):

- strip → canvas: the windows start exactly at their strip positions on a plane shown at zoom 1;
  the view offset and zoom and the windows that go to remembered plane positions all follow the
  same curve; the grid, regions and title labels fade in (labels also with the zoom);
- canvas → strip: the strip is drawn zoomed from the canvas zoom to 1 around the working area
  centre (`WorkspaceRenderElement::StripZoom`), the windows move from where the canvas drew them
  to their columns along the same curve, the view offset jumps to its target instead of running
  its own spring, the grid fades out (drawn with the last canvas view), the title labels follow
  the zoom and fade out;
- toggling again mid-way starts from what is drawn (the canvas starts at the strip's transition
  zoom).

Before, the view zoom ran on the canvas pan/zoom springs while windows with remembered
positions ran on the window-movement spring, and leaving the canvas jumped to zoom 1 in one
frame (window sizes popped) with the grid and labels vanishing. Hit-testing during the 280 ms
uses the final positions. With fullscreen/maximized windows on the canvas the strip is not
zoomed (they were not drawn zoomed). Tests: `src/layout/tests/mode_switch.rs` (first frame
equals the strip / the canvas, last frame the plain strip, mid-way re-entry without a jump).
Files: `src/layout/canvas.rs` (`ModeSwitch`), `workspace/canvas_ext.rs`,
`workspace/canvas_decor.rs`, `canvas_grid.rs` (alpha), `workspace.rs` (render wrap, animation
hooks), `scrolling/strip_snapshot.rs` (`settle_view_offset`), `render_helpers/shader_element.rs`
(a translucent shader element has no opaque region), config `CanvasModeSwitchAnim`.

Window open/close on canvas workspaces go through the same tile open/close animations as strip
windows (checked in the nested session); the .95 → 1 scale + fade of the design spec is a
`custom-shader` in the NixOS config (`modules/desktop/niri/animations.nix`), which applies to
both.

Pinned canvas windows now close where they are on screen (the closing snapshot of a pinned
window no longer moves with the plane, `ClosingWindow::set_pinned`). Frames still thin out
during a zoom animation: the compensated width is an integer that steps at fixed zoom levels,
and applying it mid-animation would change tile sizes by 2 px several times per zoom (visible
1 px jumps of every window), which is worse than the thin frame for 200 ms.

## Crisp zoom: clients render for the zoom

Measured cause of the soft canvas (nested session, kitty / GTK4 zenity / Qt6 assistant, 1x
output): every window buffer was rendered for the output scale and *resampled* to the zoom.
At 0.9 that is plain bilinear filtering (the minify shader only engaged below 0.8): every
glyph stem is smeared over two pixels with a phase that changes across the window. Text
contrast of a dense kitty crop drops from 0.74 (100%) to 0.66 at 0.9, 0.59 at 0.75 and 0.57 at
0.55 (GTK4: 0.79 → 0.66 / 0.56 / 0.52). No kernel can fix that: the glyphs were hinted for a
pixel grid that is not the one they end up on.

### What happens now

- **Per-window scale follows the zoom** (`src/layout/client_scale.rs`,
  `src/layout/workspace/client_scale_ext.rs`). Once the zoom of a canvas has been at rest for
  `CLIENT_SCALE_SETTLE` (120 ms after the zoom animation / pinch / mode switch ended), every
  window on its plane (pinned ones too) gets `wp_fractional_scale_v1.preferred_scale =
  output scale × zoom` and `wl_surface.preferred_buffer_scale = max(1, ceil(output scale ×
  zoom))`. Its logical size and position are unchanged, so a client that follows renders
  `logical × scale × zoom` pixels with a viewport of the logical size, and the canvas draws that
  buffer 1:1. One update per settle per window (`Workspace::refresh` compares with the scale
  last sent, `LayoutElement::preferred_scale_transform()`); a calloop timer
  (`Niri::refresh_client_scale_timer`) wakes the loop when the settle time is over.
- **Going back to 100%** (zoom target 1, strip mode, fullscreen / maximized, moved to a strip
  workspace or another output's strip) restores the output scale *right away* (zoom-in
  animations then downscale the fresh full-size buffers instead of magnifying small ones). A
  window entering a settled canvas gets the zoomed scale at once (also in its initial configure
  when it opens there). New popups and subsurfaces get their window's scale
  (`Niri::scale_transform_for_root`); layer-shell surfaces keep the output scale.
- **Settled zooms are on the protocol's grid.** `wp_fractional_scale_v1` speaks 1/120 steps,
  so a zoom of 0.62 would give a 493 px buffer drawn 496 px wide. With `rescale-clients` on,
  every zoom *target* (steps, `canvas-set-zoom`, fit, wheel notches, default zoom, the end of a
  pinch) is rounded to the nearest `k / (120 × output scale)` inside the step range
  (`quantize_zoom_within`), keeping the anchor point fixed: 0.62 settles at 0.6167, a 1.2 wheel
  notch from there at 0.7417; 0.4 0.5 0.55 0.75 0.9 1.0 are exact at scales 1 and 2. IPC
  reports these values.
- **1:1 composition** (`src/render_helpers/canvas_rescale.rs`): canvas elements are rescaled by
  `CanvasRescaleElement` instead of smithay's `RescaleRenderElement`. At rest an element whose
  source buffer already has (±1 px) the rescaled size but not its unscaled size gets exactly the
  source size, so client buffers rendered for the zoom and title-strip text rasterized at the
  settled zoom are drawn pixel-exact even when a client rounds its buffer size differently or
  the output scale is fractional. Positions are the rescaled, rounded ones (pixel grid).
  Damage and opaque regions are mapped with the per-axis factor actually drawn.
- **Better kernel for clients that do not follow** (`minify.rs`, `shaders/minify.frag`): while
  the zoom is at rest, textures drawn at 1–2 texels per pixel (zoom 0.5–1) use a Catmull-Rom
  kernel stretched to the pixel footprint (`MinifyMode::Sharp`, `2·ceil(2k)` taps per axis,
  ≤ 64 reads per pixel), the box filter above 2. While the zoom changes, the cheap box filter is
  used as before (bilinear above 0.8). Buffers drawn 1:1 (followers at rest) use the default
  shader. `smooth-zoom-out false` still means plain bilinear everywhere.
- **Misbehaving clients**: Chromium/Electron (tested: Obsidian 1.13, Electron) answer a scale
  below 1 by shrinking their window (800×650 → 608×509) and drawing without a viewport
  destination. A window that changes its own size within 2 s after its scale changed, while
  niri requested no other size in between, is marked (`Mapped::check_scale_resize`, logged as a warning) and keeps
  the output scale from then on; Chromium then restores its size by itself. The shrunken window
  can be visible for a frame or two. The window rule `rescale-on-canvas false` opts a window out
  up front.
- **Screencasts and screenshots**: a window that is a window-cast target keeps the output scale
  (the cast is never at the reduced resolution; on screen it is resampled with the kernel
  above). Output screenshots and casts show what is on screen. `screenshot-window` renders the
  window at the output scale as before; for a zoomed window whose client follows the zoom, that
  is its current (on-screen) resolution scaled up, i.e. exactly what is shown.
- Unchanged: strip workspaces, canvases at zoom 1, fullscreen workspaces, the overview zoom
  (not a reason to change client scales), input (the logical size does not change; clicks in
  zoomed Firefox / kitty land where drawn).

```kdl
layout {
    canvas {
        rescale-clients true   // default; false: buffers stay at the output scale (resampled)
    }
}
window-rule {
    match app-id="^(obsidian|code|chromium-browser)$"
    rescale-on-canvas false    // keep the output scale on zoomed canvases
}
```

### Measurements (nested session, 1x output, contrast of a dense text crop; 4x crops in
`wt/evidence-crisp/sheet-*.png`)

| client | follows | 0.9 before → after | 0.75 before → after | 0.55 before → after |
| --- | --- | --- | --- | --- |
| kitty 0.4x (Wayland) | yes | 0.66 → 0.72 | 0.59 → 0.72 | 0.57 → 0.66 |
| GTK4 (zenity 4.2) | yes | 0.66 → 0.76 | 0.56 → 0.72 | 0.52 → 0.60 |
| Firefox (Wayland) | yes (incl. menus) | | | |
| Qt 6.11 (assistant) | no (ignores scale changes) → kernel | 0.73 → 0.77 | 0.65 → 0.74 | 0.84 → 0.84 |
| kitty via xwayland-satellite | no → kernel | 0.66 → 0.74 | 0.59 → 0.70 | 0.57 → 0.61 |
| Electron (Obsidian) | misbehaves → auto opt-out | | | |

kitty at 0.75 is pixel-identical to kitty at 100% with an 8.25 pt font (0.75 × 11 pt); at 0.9
and 0.55 it differs only by sub-pixel cell placement. At output scale 1.25 × zoom 0.8 clients
render at exactly 1.0, at 0.7533 at 113/120 (753×565 for 800×600 logical), drawn 1:1.

Costs and limits: every client re-renders once per settle (its buffers shrink by `zoom²`, so
memory goes down when zoomed out); with 11 kitty windows a settle cost the clients ~120 ms of
CPU in total (~11 ms each, font reload included), nothing while idle. The Catmull-Rom kernel
reads up to 64 texels per pixel, but only for clients that do not follow, and only at rest. The new buffer usually arrives 1–2 frames after the scale
event; until then the old buffer is shown through the kernel, the window rectangle does not
change (frame sequence in `wt/evidence-crisp/wheel-sequence/`). kitty itself shows its old glyph
size in the new buffer for ~25 ms (one or two frames) while it reloads fonts — client
behaviour. Terminals may reflow by a column when the cell width rounds differently. The
interactive-move tile is not snapped (drawn through the box filter while dragged). The filter
switches from the box filter to the kernel when the zoom comes to rest; a pinch that ends
exactly on the scale grid changes nothing that the damage tracker sees, so a non-following
window keeps the box filter until it next repaints. Snapping applies to textures of at least
8×8 px (solid colours and shaders report a 1×1 source and are never snapped).

### Files

| File | Change |
| --- | --- |
| `src/layout/client_scale.rs` (new) | `CLIENT_SCALE_SETTLE`, `quantize_zoom(_within)`, `zoomed_client_scale`, tests |
| `src/layout/workspace/client_scale_ext.rs` (new) | rest tracking, deadline, `canvas_settle_zoom`, per-window target scale, `sync_client_scales` |
| `src/render_helpers/canvas_rescale.rs` (new) | `CanvasRescaleElement` (snapping rescale), tests |
| `src/render_helpers/minify.rs`, `shaders/minify.frag` | `MinifyMode` (Off / Box / Sharp), Catmull-Rom path, per-axis minification |
| `src/render_helpers/clipped_surface.rs` | passes the buffer transform to `clipped_program` |
| `src/layout/workspace.rs` | `mod client_scale_ext`; `Canvas` variant type; window scale on enter / output scale change / initial configure; sync in `refresh` |
| `src/layout/workspace/canvas_ext.rs` | snapping + mode in `render_canvas`; quantized targets (animate, mode switch, config, default mode, pinch end); rest tracking in `sync_canvas` |
| `src/layout/canvas.rs` | `WorkspaceCanvas.zoom_rest`; `Layout::{has_canvas_pan_gesture, canvas_zoom_direction}` |
| `src/layout/mod.rs` | `mod client_scale`; `LayoutElement::{preferred_scale_transform, keeps_output_scale}` (defaults); `Layout::client_scale_deadline` |
| `src/window/mapped.rs`, `src/window/mod.rs` | scale cache, resize-on-scale-change detection, `rescale_on_canvas` rule |
| `src/handlers/{compositor,xdg_shell,mod}.rs` | subsurface / popup / IME popup scale from their window; resize detection after commits |
| `src/niri.rs` | `client_scale_timer`, `scale_transform_for_root`, `refresh_canvas_cursor` call |
| `niri-config/src/{canvas,window_rule,lib}.rs` | `rescale-clients`, `rescale-on-canvas`, tests, snapshot |
| `src/layout/tests/client_scale.rs` (new), `src/tests/canvas_input.rs`, `src/layout/tests/{canvas,mode_switch}.rs` | tests; settled 0.62 is 74/120 now |

No IPC changes.

## Canvas cursors

`src/input/canvas_cursor.rs` (rule in `canvas_cursor()`, recomputed every event loop
iteration after the pointer contents; shown through an override in `CursorManager` that never
touches the client's cursor state):

| Situation | Cursor |
| --- | --- |
| canvas pan in progress (Mod+LMB / Mod+MMB drag, touchpad pan), anywhere | `grabbing` |
| empty canvas space, Mod held alone (and wheel zoom on), zoom animating downwards | `zoom-out` |
| empty canvas space, Mod held alone | `zoom-in` |
| empty canvas space, otherwise | `grab` |
| over a window (surface, border, title strip) or a top/overlay layer surface | client's / regular |
| strip workspaces, other grabs (move, resize), overview, screenshot UI, lock screen, switcher, hot corner, hidden pointer, tablet | regular (unchanged) |

"Empty canvas space" counts background and bottom layer surfaces as empty (like Mod+LMB
panning). Releasing Mod, leaving the canvas, entering a window or ending the pan restores the
previous cursor on the next loop iteration. Standard cursor-shape names are used, so any Xcursor
theme with `grab`, `grabbing`, `zoom-in`, `zoom-out` shows them (Adwaita 50 and Bibata have
them; checked in the nested session with Bibata-Modern-Ice, see
`wt/evidence-crisp/cursors/`). Tests: `canvas_cursor` unit tests, `src/tests/canvas_input.rs`
(`canvas_cursors_follow_the_rule`, `canvas_cursor_only_on_canvases`).


## Canvas: windows snap to windows

While a window is moved interactively over a canvas (Mod+drag, title strip), its edges snap to
the edges of the other windows on that canvas: flush with another window's left/right or
top/bottom edge, or one layout `gaps` beside it. Each axis snaps on its own, within 8 logical
px on screen (`canvas::SNAP_DISTANCE`), and only to windows that overlap it on the other axis
(within the gap plus that distance). Windows are the only targets: never the grid, regions or
the output. Two things keep it from feeling jerky:

- a window the dragged one overlaps (it is carried across it) does not pull at all;
- snapping is off until the pointer is `2 × SNAP_DISTANCE` away from where the move started
  (`InteractiveMoveData::canvas_snap_from`), so a window sitting snapped to a neighbour leaves
  it smoothly instead of sticking and then jumping.
 The shift is kept in unzoomed units in `InteractiveMoveData::canvas_snap` and added
in `tile_render_location`, so drawing, hit-testing and the drop all use the snapped position.
Off canvases and in the overview the shift is zero.

A title-strip press that turns into a drag no longer counts as the first click of a double
click: grabbing the title again right after a drop moved the whole canvas (double click = fit /
zoom 100 %) instead of the window, which felt like the window snapping somewhere.

| File | What |
| --- | --- |
| `src/layout/canvas.rs` | `SNAP_DISTANCE`, `snap_delta`, `Layout::interactive_move_canvas_snap` |
| `src/layout/mod.rs` | `canvas_snap` field, `tile_render_location_unsnapped`, update in `interactive_move_update` |
| `src/input/move_grab.rs` | clear `last_title_bar_click` when a move starts |
| `src/layout/tests/canvas.rs` | `snap_delta_meets_window_edges_only`, `interactive_move_snaps_to_the_drawn_neighbour` |

No config or IPC changes.

## `open-maximized-to-edges false` refuses late maximize requests too

Upstream applies the rule only to a maximize request made before the window's first commit.
Firefox/Zen (GTK restoring `sizemode=maximized`) and Electron apps ask a moment later — after
the initial configure, or just after mapping — and were maximized to the edges anyway, under
the shell's header and bar. With the rule set to `false`, `maximize_request` now ignores the
request in those states as well and only sends a configure with the unchanged state.
Maximizing with binds (`maximize-window-to-edges`) is unaffected; unmaximize requests are
honoured as before.

## Touchpad and touchscreen gestures

Continuous, native gestures for moving around a canvas, switching workspaces, opening the
overview and resizing windows, on the touchpad and on the touchscreen (Surface Laptop 4). No
new options; four new bind triggers that turn the vertical 4-finger swipes into discrete ones
(see "Config"), all optional. Supersedes the touchpad lines of "Canvas pointer input" where
they differ (pinch).

### Gesture table

"Plane" is the empty place of a canvas (no window, no layer surface except a background one).
"Mod" is the compositor's mod key, decided when the gesture starts. "Next workspace" is the one
below.

| Gesture | Canvas, over the plane | Canvas, over a window | Strip workspace |
| --- | --- | --- | --- |
| Touchpad 2-finger scroll | pans the canvas | to the app | to the app |
| Touchpad pinch | zooms the canvas at the pointer | to the app | to the app |
| Touchpad Mod + pinch | zooms the canvas at the pointer | resizes that window proportionally (both axes by the pinch scale; libinput gives only a scale) | resizes the window under the pointer, else the focused one, proportionally |
| Touchpad 3-finger swipe | pans the canvas (any direction) | pans the canvas | horizontal: scrolls the strip; vertical: switches workspaces |
| Touchpad Mod + 3-finger swipe | resizes the window under the pointer, else the focused one, per axis (dx width, dy height): the touchpad's non-proportional resize | same | same |
| Touchpad 4-finger swipe up / down | niri's overview opens / closes with the fingers (with a `TouchpadSwipe4Up` / `TouchpadSwipe4Down` bind: the bind, once) | same | same |
| Touchpad 4-finger swipe left / right | workspace switch (natural scrolling on: fingers left = next, right = previous; off: the other way round) | same | same |
| Touchscreen 1-finger drag | pans the canvas (after 8 px, not from within 100 px of an edge) | to the app | to the app |
| Touchscreen 2 fingers | both on the plane: pan + pinch zoom at the fingers | to the app | to the app |
| Touchscreen Mod + 2 fingers on a window, moving together | pan (as without Mod) | drags the edge / corner nearest to where the fingers landed, 1:1 in view px, like Mod + right-button drag (edges picked by the same function) | same (edges the layout cannot move do nothing, as with the mouse) |
| Touchscreen Mod + 2-finger pinch (fingers spreading / closing) | pan + pinch zoom (as without Mod) | resizes it per axis, width following the fingers' horizontal distance and height their vertical distance (1:1 in view px), locked to one axis when the start is clearly sideways or vertical | same |
| Touchscreen 1-finger touch on a client without `wl_touch` (GPUI: the ashd shell, Zed) | — | emulated mouse: press, drag, release (see "Touch for clients without wl_touch"), on panels also in the open overview | same |
| Touchscreen 3-finger drag | pans the canvas (+ zoom when the spread changes > 10 %) | same | horizontal: scrolls the strip; vertical: switches workspaces |
| Touchscreen 4-finger swipe up / down (or more fingers) | niri's overview opens / closes with the fingers (with a `TouchscreenSwipe4Up` / `TouchscreenSwipe4Down` bind: the bind, once) | same | same |
| Touchscreen 4-finger swipe left / right | workspace switch, following the fingers (fingers left = next, right = previous) | same | same |

None of the touchscreen gestures start in the screenshot UI, the recent-windows switcher, the
exit dialog or while locked. In niri's own overview only the vertical 4-finger swipe does; one,
two and three fingers keep niri's behaviour there (scroll, workspace switch, long-press window
drag, tap to pick a window). A finger on a panel (top and overlay layers) goes to the panel, as
outside the overview.

Both pinch resizes go through niri's interactive resize (strip: column width and window
height; canvas: the floating size through the zoom; an axis the layout cannot change does
nothing); the pinch's common movement is ignored (the window does not move).

### Behaviour

Touchpad:

- **3-finger swipe on a canvas pans it in any direction** (it used to switch workspaces when it
  started vertically), with the same glide on release (none if libinput cancels the gesture).
  On strip workspaces and in the overview the 3-finger swipe is unchanged (horizontal scrolls
  the strip, vertical switches workspaces).
- **4-finger swipe up / down opens / closes niri's overview, following the fingers** (niri's
  own overview gesture: 300 units from closed to open, snapping on release to the side the
  movement and its speed point to; taken back, it ends where it began). The movement up to the
  decision counts. Up and down are the physical direction (natural scrolling does not flip
  them). Down with the overview closed does nothing, not even a moment of "open" on the IPC;
  up with it open only gives the rubber band. Decided after 16 units of movement from the
  dominant axis. **With a `TouchpadSwipe4Up` / `TouchpadSwipe4Down` bind** the swipe fires that
  bind once instead, and the rest of the swipe is swallowed; nothing else starts.
- **4-finger swipe left / right switches workspaces** on every workspace kind (niri's
  continuous workspace switch, fed from the horizontal movement, snapping on release). With
  natural scrolling (the usual touchpad setting) fingers left = the next workspace (below),
  fingers right = the previous one; without natural scrolling the other way round, as the
  vertical switch behaves.
- **Pinch**: over the empty canvas plane it zooms the canvas around the pointer, with or
  without Mod. **Mod + pinch over a window resizes that window** (spread = bigger), any finger
  count libinput reports; on a strip workspace Mod + pinch with no window under the pointer
  resizes the focused window. Without Mod a pinch over a window goes to the application,
  whatever the finger count (before, 3+ finger and Mod pinches over canvas windows zoomed the
  canvas).
- **Mod + 3-finger swipe resizes** the window under the pointer (else the focused one):
  horizontal movement changes the width, vertical the height (the window grows to the right
  and bottom). It is niri's interactive resize, so in the strip it is the column width and the
  window height, on a canvas the floating size through the zoom. Mod only matters when the
  swipe decides its direction (after 16 units); releasing Mod mid-swipe keeps resizing. The
  movement is not inverted by natural scrolling: fingers right = wider.
- **Two-finger scroll over the empty canvas plane pans it** like a map (1:1 in view pixels,
  times the touchpad `scroll-factor`), with the glide on the scroll stop. "Empty" means no
  window and no layer surface under the pointer, except a background-layer one (a wallpaper):
  over a wallpaper the scroll pans too. Once a scroll pan started it continues until the
  fingers lift, also if the pointer ends up over a window. Scroll over a window, a bar or a
  bottom-layer surface goes to it as before. Mod+scroll still zooms; other modifiers go to the
  binds.

Touchscreen (the common movement of the fingers drives everything):

- **3-finger drag on a canvas pans it**, the plane following the fingers, with the glide on
  release. Spreading or pinching the fingers zooms around the centroid at the same time, once
  the spread changed by about 10 % (a dead zone, so a plain drag does not wobble the zoom).
- **3-finger drag on a strip workspace**: horizontal scrolls the strip, vertical switches
  workspaces (niri's gesture machinery, following the fingers, snapping on release).
- **2-finger pinch/drag on a canvas** where both fingers landed on the empty plane: zoom around
  the centroid and pan. Two fingers of which one landed on a window go to the app.
- **1-finger drag that starts on the empty canvas plane pans it** (after 8 px; a shorter touch
  stays a tap, which focuses the output as before). Touches starting within 100 logical px of
  an output edge never start this pan, so the edge swipes of the gesture daemon (shell panels)
  are left alone.
- **4-finger swipe** (the most fingers down at once is 4 or more): up opens niri's
  overview following the fingers (300 px from closed to open, otherwise like the touchpad's),
  and down closes it the same way;
  with a `TouchscreenSwipe4Up` / `TouchscreenSwipe4Down` bind the swipe fires that bind once
  instead. Left / right switches workspaces following the fingers (fingers left = the next
  workspace). There is no finger-count resize any more (it was 4 fingers).
- **Mod + 2-finger pinch on a window resizes it per axis**: the width follows the change of the
  fingers' horizontal distance, the height that of their vertical distance, 1:1 in view pixels
  (pulling the fingers 100 px apart sideways makes the window about 100 px wider, through the
  canvas zoom). Decided once the per-axis distances changed by 16 px: if one axis' change is
  at least twice the other's the resize is locked to it for the rest of the gesture (the
  recording shows the other axis drifting by up to ~8 px over 5–10 frames), else both follow.
  The fingers' common movement is ignored. Only fingers present in two consecutive frames
  count, so a finger dropping out holds the size and one coming back re-anchors without a
  jump. **If the two fingers instead move together** (the change of their distance is less than
  1.5 × their common movement at the 16 px decision; ambiguous cases count as together), it is
  a **corner drag**: niri's interactive resize with the edges `Layout::resize_edges_under`
  picks for the point where the fingers' centroid landed (the function niri's Mod + right-button
  resize uses), following the fingers' common movement 1:1 in view px. 1.5 because fingers
  moving together change their distance by at most ~8 px over 5–10 frames in the recording
  (ratio ≤ 0.5 at 16 px), while a spread with one finger held still has ratio 2. No
  double-tap reset (the mouse's double right-click) on touch. Both fingers must land on a
  window with Mod held; the first
  finger's Mod + touch window move (niri) is ended by the claim, so the window may have moved a
  little before the second finger landed, and the second finger no longer toggles floating
  during such a move. Without Mod a 2-finger pinch on a window goes to the app as before.
- **Delivery**: the moment a sequence becomes a compositor gesture (third finger down at once,
  second plane finger down, or a plane finger starting to drag), the touch points already
  delivered to clients are cancelled (`wl_touch.cancel`), and no further touch event of the
  sequence is delivered until every finger is up and none came back within 80 ms. The action
  (pan, strip swipe, resize) is decided once the fingers moved 16 px or the spread changed by
  the dead zone, from the **most fingers that were down at once** in the sequence so far, and
  kept until the end; after that the gesture follows whatever fingers are down. With fewer
  than 4 fingers the decision waits until 50 ms after the finger count last went up
  (`TOUCH_SETTLE`): the panel reports the fourth finger of a 4-finger swipe late (seen on the
  laptop: 4-finger swipes decided as 3 fingers after 16 px). The movement of the wait is
  applied at the decision (strip scroll, workspace switch, pan), so nothing is lost; a
  3-finger gesture starts at most 50 ms after its third finger landed.
- **Flickering touchscreens** (the Surface Laptop 4 through `iptsd` loses contacts for a frame
  or a few, see "Touchscreen recording" below): a finger that drops out and comes back, in the
  same or another slot, neither moves the gesture nor loses its movement; when all fingers
  vanish for up to 80 ms the gesture goes on (a one-finger pan stays one pan, without the 8 px
  threshold again), and it ends 80 ms after the last finger lifted, with the release velocity
  of the real last movement. A slot the device hands to another finger (it jumps) is ignored
  for that frame. A touch landing within 80 ms after a touch that could not start a plane pan
  (on a window, near an edge) cannot start one either, so a flickering edge swipe stays an
  edge swipe. Sequences that are never claimed are delivered exactly as they arrive.
- Not in the overview, the screenshot UI, the recent-windows switcher, the exit dialog, while
  locked, or while a touch grab (Mod+touch move, overview touch) is active: touch behaves as
  before there. Two exceptions: the second finger of a Mod + pinch may end the first finger's
  Mod + touch window move, and **the fourth finger down in the overview takes the touch over**
  from niri's overview touch for the vertical 4-finger swipe. The first finger then taps
  nothing (no window picked, no workspace entered), and a scroll or workspace switch it had
  begun snaps to the nearest stop as if it had been held still. While the first finger drags a
  window (after its long press) more fingers do not take over. A horizontal 4-finger swipe in
  the overview does nothing.

### Mechanism

- `src/input/gesture_ext.rs` holds everything. `classify_touchpad_swipe(fingers, cx, cy,
  canvas, overview, mod)` is the pure decision of a touchpad swipe; `on_gesture_swipe_begin`
  now arms the existing 16-unit decision (`gesture_swipe_3f_cumulative`) for 4 fingers too
  (with `gesture_swipe_fingers`), and `State::touchpad_swipe_decide` starts the chosen
  gesture.
  The decision accumulates the physical (not natural-scroll inverted) deltas. The swipe update
  feeds a gesture resize with the raw deltas, the canvas pan with the natural-scroll-adjusted
  ones as before, and the workspace switch with the adjusted vertical delta, or the horizontal
  one when `Niri::gesture_swipe_ws_horizontal` (4 fingers left / right). A swipe that fired a
  bind or does nothing sets `Niri::gesture_swipe_swallow`: its updates and end go nowhere.
  The overview gesture gets the raw vertical movement. What came before the decision is
  collected in a `SwipeTracker` with its event times (`Niri::gesture_swipe_undecided_up`,
  `TouchTracker::decide_up`) that the gesture starts with (`Layout::overview_gesture_begin_with`):
  it counts once for the position, and at its real speed for the velocity, so a slow nudge that
  ends just after the decision is not taken for a flick.
- Vertical 4-finger swipes: `State::swipe_trigger_has_bind(trigger)` looks the trigger up like
  a pointer bind (`find_pointer_bind`, current modifiers). With a bind
  `State::fire_swipe_trigger(trigger, time)` runs it once with `handle_bind` and the rest of
  the swipe is ignored. Without one `State::overview_swipe_begin` starts
  `Layout::overview_gesture_begin_with` (not for a swipe down with the overview closed, because the
  layout counts as "overview open" for the whole gesture). The touchpad then feeds it from the
  swipe updates; the touchscreen (decision: `classify_touch(peak, movement, canvas,
  mod_pinch)`, pure) enters `TouchMode::Overview` and feeds the centroid's movement. An
  open overview does not end a claimed sequence across an all-fingers dropout.
- Four fingers in the overview: `TouchOverviewGrab` has the touch since the first finger.
  `State::touch_overview_take_over`, asked for every finger the tracker would deliver, claims
  the sequence with the fourth one if there is no touch grab, or a `TouchOverviewGrab` whose
  `take_over(time)` agrees (not while it drags a window). The usual cancel of a claim then ends
  the grab; its `on_ungrab` skips the tap and ends a scroll / workspace switch with a release
  time 1 s later, so without velocity. `touch_gesture_decide` ignores everything but the
  vertical 4-finger swipe while the overview is open.
- Pinch resize: `GestureResize::base` (the window's size at the start in view pixels,
  `Layout::interactive_resize_view_size`: size × canvas zoom for canvas floating windows)
  makes it a pinch resize: `State::gesture_resize_scale(scale)` sets the delta to
  `base × (scale − 1)` (scale clamped to 0.05–20) instead of accumulating movement, so movement
  never resizes or moves it. Touchpad: `on_gesture_pinch_begin` tries
  `State::touchpad_pinch_resize_begin` (Mod, window under the pointer, else on a strip the
  focused window) before the canvas zoom (`canvas_pinch_begin`, now only over the empty plane);
  `Niri::pinch_resize` routes updates (scale × `pinch-sensitivity`) and the end. Touchscreen:
  `TouchTracker::down_with(…, mod_window)`; a second finger with both fingers `mod_window`
  (Mod held, on a window, no grab but the implicit one or niri's touch `MoveGrab`) claims with
  `mod_pinch`; `touch_cancel_delivered` then also cancels through that `MoveGrab`, which ends
  the window move. `TouchTracker::step` also gives the change of the per-axis extent of the
  fingers present in both samples (`last_extent_delta`: for two fingers their horizontal and
  vertical distance). The Mod + pinch decides on 16 px of that change (`decide_extent`),
  `resize_axes` picks the axes (`TOUCH_RESIZE_AXIS_LOCK` = 2), and the touchscreen resize is a
  plain gesture resize fed with the extent change on those axes (the accumulated change at the
  decision, then each frame's). The touchpad Mod + pinch keeps the scaled resize.
- Gesture resize: `Niri::gesture_resize: Option<GestureResize { window, delta, factor }>`.
  `gesture_resize_begin` activates the window and calls `Layout::interactive_resize_begin(window,
  RIGHT | BOTTOM)`; updates accumulate the delta (touchpad: × output width / 1200, like the
  strip gesture) or set it from the pinch scale (below) and call `interactive_resize_update`; any failure (window
  gone or unmapped, resize refused) ends it. `gesture_resize_end` (swipe end, cancelled or not;
  touch release, cancel, device removal) calls `interactive_resize_end`, so no interactive
  resize state stays behind. A swipe that never moved far enough is swallowed at its end
  instead of sending a stray `gesture_swipe_end` to the client.
- Scroll pan: `State::canvas_scroll_pan` runs in `on_pointer_axis` right after the Mod+scroll
  zoom. It uses the pointer kind of canvas pan gesture (`is_touchpad = false`, view pixels) and
  `Niri::canvas_scroll_pan` remembers that the scroll owns it; an event with both axes 0 (the
  libinput scroll stop) ends it with the glide.
- Touchscreen: `TouchTracker` (pure, in `Niri::touch_tracker`) records the touch points and
  returns a `TouchVerdict` (`Deliver` / `Swallow` / `Claim`) for each down/motion/up; the
  `on_touch_*` handlers return early for anything but `Deliver`. "Gestures allowed" ignores
  smithay's implicit `TouchDownGrab` (held while a delivered finger is down;
  `gesture_ext::has_touch_grab`): counting it as a grab made every multi-finger claim
  impossible on real input, because the first finger of such a gesture is always delivered.
  On `Claim`, `State::touch_cancel_delivered` sends a motion to the current position of each
  delivered slot and then `TouchHandle::cancel` (through that implicit grab, which the cancel
  ends): smithay only cancels slots with events in the current frame, and after the cancel it
  has no focus for those slots. `touch_forwarded_since_frame` skips `TouchHandle::frame` for
  frames that only had swallowed events (smithay warns otherwise).
- Movement is sampled once per touch frame (`on_touch_frame` → `State::touch_gesture_frame`;
  callers without frame events get a sample whenever a slot has a second event since the last
  one). `TouchTracker::step` returns the mean movement of the slots down in both samples, the
  spread ratio of those slots and their previous centroid. Slot movements faster than
  `TOUCH_MAX_SPEED` (8 px/ms) or `TOUCH_SWAP_DISTANCE` (48 px) longer than the others' (their
  median, or the shorter of two) are left out as slot hand-overs. When no slot is common
  (after all fingers vanished, or all slots changed), each finger is matched to the closest
  finger of the last sample with fingers, within `TOUCH_BRIDGE_DISTANCE` (64 px) or twice the
  distance the gesture moved at its last speed, and the mean of the matched jumps is the step.
  `TouchTracker::peak` counts the most fingers down at once.
- When the last finger of a claimed sequence lifts, `TouchTracker::lifted_at` records the time
  and a calloop `Timer` of `TOUCH_DROPOUT_GRACE` (80 ms) is inserted
  (`Niri::touch_grace_timer`); a finger landing in time removes the timer and continues. The
  timer (`State::touch_gesture_grace_expired`), or the next touch-down if its event time is
  later than the grace (the timer had no chance to run), or a touch-down while gestures are
  not allowed (locked, a touch grab, ..., but not just the overview), ends the gesture with
  `lifted_at` as release time: `canvas_pan_gesture_end(Some(lifted_at))`, and the new `view_offset_gesture_end_at` /
  `workspace_switch_gesture_end_at` (layout, monitor, workspace, scrolling), which take the
  release time instead of "now" for the idle sample they add to the swipe tracker; otherwise
  the 80 ms wait would halve the release velocity of a strip swipe. The overview has
  `overview_gesture_end_at` (layout) for the same reason.
- `State::touch_gesture_step` decides the mode (from `peak`) and drives `canvas_pan_gesture_*`
  (pointer kind, negated delta; on the decision the movement since the claim is applied too,
  so the plane follows the fingers exactly) together with `canvas_zoom_gesture_*` (around the
  previous centroid), `view_offset_gesture_*` / `workspace_switch_gesture_*`
  (`is_touchpad = false`, like the Mod+MMB drag), or the gesture resize.
- Logging (target `niri::input::gesture_ext`): `debug` lines for the claim (reason, fingers
  down), the decision (mode, peak, fingers down, movement; for `Ignore` the reason), a finger
  coming back within the grace time, pinch zoom start, a layout gesture lost mid-way, and the
  end (mode, reason: `lifted`, `lifted (grace time over)`, `lifted (gestures not allowed
  now)`, `cancelled`, `stale`; peak). `trace` lines for every finger down while claimed, all
  fingers up, bridged gaps and ignored slot hand-overs. niri logs `niri=debug` unless
  `RUST_LOG` is set, so the debug lines are in the journal of `niri.service`:
  `journalctl --user -u niri -f | grep 'touch gesture'`. For the trace lines too, start niri
  with `RUST_LOG=niri=debug,niri::input::gesture_ext=trace`.
- Robustness: every layout call returns `None`/`false` when its gesture is gone (workspace
  switched, mode toggled, window closed), and the touch mode then turns into `Ignore`, which
  swallows the rest of the sequence. libinput touch cancel and removal of a touch device end
  and reset the touchscreen gesture (and remove the grace timer). A new touch arriving 5 s
  after the last event of a sequence that never finished (lost ups) drops that sequence
  instead of blocking the screen.

### Touch for clients without wl_touch

GPUI (the ashd shell's bar, rail, dock, overview, quick settings, launcher; Zed; the file
manager) never binds `wl_touch`, so touches on its surfaces reached nobody. Now a one-finger
touch that the touchscreen gestures leave to the client (verdict `Deliver`) and that lands on
a surface of a client with no `wl_touch` on the seat becomes a left-button mouse press, drag
and release (`src/input/touch_pointer.rs`).

- Detection: smithay's `TouchHandle::client_touch(&client)` lists the client's `wl_touch`
  objects; none means the client cannot get touch. Not for the background layer (wallpaper:
  the empty plane stays the gestures'), not while locked, in the screenshot
  UI, the recent-windows switcher or the exit dialog, not during a touch grab of niri's or a
  pointer grab (a mouse button held). Clients with `wl_touch` get touch as before.
- In niri's overview, also while a swipe opens or closes it, only surfaces on the top and overlay
  layers get the emulated mouse, inside their input region: the bar, the rail, the dock, the
  search field and its results. Everything else there, bottom and background surfaces included,
  belongs to the overview (`PointContents::overview`) and keeps its touch. A tap on a panel does
  not close the overview and picks no window or workspace under it; four fingers of which the
  first landed on a panel still close the overview, and the panel gets no click. A touch keeps
  its owner to the end: an overview drag that passes over a panel presses nothing there, and a
  drag from a panel over a window goes on in the panel. While one finger holds a panel, another
  one beside it is the overview's. Known limit: a finger that lands within 80 ms after one left a
  panel is taken for the same one ("Dropouts" below) wherever it lands, so a quick tap on a window
  right after one on a panel does nothing.
- Emulation: niri's own pointer handlers get a synthetic absolute motion and a left button
  (`EmulatedPointer` backend), so focus, activation, Mod + click, title bars and grabs behave
  as for a mouse. The hot corner is not triggered and the cursor stays hidden (pointer
  visibility `Hidden` while pressed, `Disabled` after). After the release the pointer focus
  leaves the surface (`move_cursor` with the pointer disabled), so no hover stays behind. One
  emulated pointer at a time: other fingers go their usual (touch) way.
- Dropouts: a tap (lifted within 250 ms, moved at most 8 px) releases at once: the click
  comes with the lift, no added delay. A finger landing within 80 ms after that is the same
  finger flickering and does nothing (so no double click; a real double tap faster than 80 ms
  between lift and second touch counts once). Anything else (drag, long press) keeps the
  button held 80 ms after the lift; a finger back within it continues the drag without a new
  press; then the release, at the lift's time.
- Claimed by a gesture (a third finger, Mod + pinch, …): the pointer grab is dropped, the
  pointer leaves the surface with the button still held, then the button is released with no
  focus: the client saw press and leave, never a release, so no click.
- Edge swipes: the edge-swipe daemon (lisgd) reads the touch device directly; a swipe from the
  very edge over the bar or rail would otherwise be a press there plus a drag. Touches starting
  within 16 px of an output edge (`TOUCH_EMULATION_EDGE`; the recorded edge drag started at
  x = 0) press nothing while they move: if they lift as a tap they click then, if they move
  more than 8 px nothing is sent. If the surface has gone by the time the finger lifts, there is
  no click either. Whether a press-drag-release from the edge would have clicked
  in GPUI depends on the element (a click needs press and release on the same element; but
  mouse-down handlers act at once), so the rule avoids it either way.
- Tested (`cargo test -p niri ashd_touch_pointer`, two clients: one without `wl_touch`, one
  that binds it): a tap = enter at the surface-local position, press, release at once, leave
  after the grace time, cursor hidden; a drag = motions between press and release, release
  after the grace time; the touch-capable client gets `wl_touch` down / motion / up and no
  pointer events; a sequence claimed by three fingers ends with press and leave and no
  release; a 20 ms dropout mid-drag keeps the button; a flickering tap is one click; an edge
  swipe sends nothing, an edge tap clicks; the real grace timer releases; the recorded
  1-finger drag (moved 200 px off the edge, 12 all-up gaps) is one press and one release. In the
  overview, with a surface that takes input only in a part of it: a tap clicks and leaves the
  overview and the active window alone (open, half open under a swipe, with the cursor hidden by
  typing), a tap beside the input region picks the window there, drags stay with whoever got the
  press, four fingers close the overview without a click, bottom and background surfaces get
  nothing, a tap at the edge picks nothing once the surface there is gone, and closing the overview under a held finger leaves no button or grab behind. Not
  tested: GPUI itself, Zed, hardware.

### Touchscreen recording

`src/tests/fixtures/surface-touch-trace.json` is a recording of the raw evdev stream of the
real Surface Laptop 4 touchscreen (`iptsd` virtual device, no `iptsd` preset for this panel)
while the user did gestures: one entry per SYN_REPORT with the contacts down in it (device
units 9600 × 7200 over the 1664 × 1109 logical output). Measured from it:

- Frames every 7 or 13 ms alternately. A slow 3-finger drag (t = 33.3–38.1 s) changes its
  contact count 44 times (3 in 362 frames, 2 in 109, 1 in 5); single contacts vanish for
  7–33 ms there and 7–60 ms in the quick swipes, and come back, sometimes in another slot.
- All contacts vanish at once for 7–47 ms inside a gesture: 12 times in a slow 1-finger drag
  (t = 39.8–42.9 s, jumps of 16–47 px across the gaps), twice in a quick vertical swipe (one
  jump of 150 px at 4 px/ms). Separate gestures were at least 247 ms apart.
- The device sometimes hands a slot, with its tracking id, to another finger: the slot jumps
  55–338 px in one frame while the other fingers move 0–16 px. Real finger movement between
  two frames is at most about 40 px (5.7 px/ms).
- Once a value was missing (the y of a contact landing on the row of the slot's previous one);
  the replay keeps the slot's last value, as the kernel does.
- The recorded 1-finger drag starts at x = 0, inside the 100 px edge margin, so it is (by
  design) an edge swipe and never a plane pan; before the fix its flicker turned its later
  fragments into plane pans anyway.
- The spread of the slow 3-finger drag grows by about 14 % on its own, more than the 10 %
  pinch dead zone: on a canvas such a drag also zooms a little (to 0.98 in the replay).

### Config

Four bind triggers, written like keys (case-insensitive, modifiers allowed, release sections
refused): `TouchpadSwipe4Up`, `TouchpadSwipe4Down`, `TouchscreenSwipe4Up`,
`TouchscreenSwipe4Down`. They fire once per swipe, as a press. The hotkey overlay names them
"Touchpad 4-Finger Swipe Up" etc. and shows them when they have a `hotkey-overlay-title`
(the overlay lists each action once). Example for the ashd shell:

```kdl
binds {
    TouchpadSwipe4Up hotkey-overlay-title="Overview" { spawn "ashd" "overview" "--open"; }
    TouchpadSwipe4Down hotkey-overlay-title="Close overview" { spawn "ashd" "overview" "--close"; }
    TouchscreenSwipe4Up { spawn "ashd" "overview" "--open"; }
    TouchscreenSwipe4Down { spawn "ashd" "overview" "--close"; }
}
```

Without these binds the swipes open / close niri's own overview, following the fingers.

### API

`niri-config`: `Trigger::{TouchpadSwipe4Up, TouchpadSwipe4Down, TouchscreenSwipe4Up,
TouchscreenSwipe4Down}`, `Trigger::is_swipe`. `gesture_ext`: `classify_touchpad_swipe`,
`SwipeAction`, `classify_touch`, `TouchKind`, `GestureResize`, `TouchTracker`,
`TouchPoint`, `TouchMode`, `TouchVerdict`, `has_touch_grab`, constants
`SWIPE_DECIDE_DISTANCE`, `TOUCH_DECIDE_DISTANCE`, `TOUCH_PLANE_DRAG_DISTANCE`,
`TOUCH_EDGE_MARGIN`, `TOUCH_PINCH_DEAD_ZONE`, `TOUCH_DROPOUT_GRACE`. `State`:
`touchpad_swipe_decide[_with]`, `gesture_resize_{begin,update,end}`, `canvas_scroll_pan`,
`touch_gesture_{down,motion,up,frame,cancel,grace_expired}`, `fire_swipe_trigger`,
`swipe_trigger_has_bind`, `gesture_resize_begin_pinch`, `gesture_resize_scale`,
`touchpad_pinch_resize_begin`. `Layout`: `overview_gesture_begin_with`, `overview_gesture_end_at`,
`view_offset_gesture_end_at`, `workspace_switch_gesture_end_at` (the last two also on
`Monitor`, `Workspace`, `ScrollingSpace`). `Niri` fields: `gesture_swipe_fingers`,
`gesture_swipe_undecided_up`, `gesture_resize`,
`canvas_scroll_pan`, `touch_tracker`, `touch_grace_timer`, `touch_forwarded_since_frame`,
`gesture_swipe_swallow`, `gesture_swipe_ws_horizontal`, `pinch_resize`. `Layout`:
`interactive_resize_view_size`; `Workspace::canvas_resize_view_scale`. No IPC changes; config:
the four triggers.

### Files

| File | Change |
| --- | --- |
| `src/input/gesture_ext.rs` (new) | everything above, plus unit tests of the classification and the touch tracker |
| `src/input/mod.rs` | swipe begin/update/end, scroll pan hook in `on_pointer_axis`, `on_touch_*` verdicts, per-frame sampling in `on_touch_frame`, `touch_cancel_delivered`, frame skipping, device removal |
| `src/niri.rs` | the `Niri` fields above |
| `src/layout/{mod,monitor,workspace,scrolling}.rs` | `view_offset_gesture_end_at` / `workspace_switch_gesture_end_at` / `overview_gesture_end_at` (release time); test-only `has_view_offset_gesture` / `has_workspace_switch_gesture` |
| `src/tests/ashd_gestures.rs` (new) | fixture tests (below) |
| `src/tests/ashd_touch_replay.rs` (new), `src/tests/fixtures/surface-touch-trace.json` (new) | replay of the real touchscreen recording through `on_touch_*` |
| `src/tests/test_input_backend.rs` | `TestTouchEvent`, `TestGestureEvent`: touch and touchpad swipe / pinch events for the test input backend |
| `src/input/touch_overview_grab.rs` | `is_move`, `take_over` (a 4-finger swipe takes the touch over in the overview) |
| `src/input/touch_pointer.rs` (new) | pointer emulation for clients without `wl_touch` |
| `src/tests/ashd_touch_pointer.rs` (new) | its fixture tests |
| `src/tests/client.rs` | test client: optional `wl_touch` (`bind_touch`) and its events, `set_input_region` |
| `niri-config/src/binds.rs`, `src/ui/hotkey_overlay.rs` | the swipe triggers, their parsing and names |
| `src/input/canvas_actions.rs` | touchpad pinch zoom only over the empty canvas plane |
| `src/layout/tests.rs` | `CanvasInputOp::PinchPanUpdate` (zoom + pan in one step, as the touchscreen does) in the randomized tests |

### Limitations

- The touchpad and touchscreen pans share the workspace's single pan gesture with the Mod+MMB /
  Mod+LMB mouse pan (all three are the pointer kind except the 3-finger touchpad swipe);
  starting one replaces another that is running at the same time.
- The 3-finger touchscreen gesture claims the sequence as soon as the third finger lands, also
  for a 3-finger tap (apps never see 3-finger touches now).
- The edge margin (100 logical px = 150 physical px at scale 1.5) is a guess at the gesture
  daemon's margin; change `TOUCH_EDGE_MARGIN` if one-finger plane pans and edge swipes still
  collide.
- Touch at zoom ≠ 1 is still activate-only for windows (see "Canvas pointer input").
- Touchpad Mod + 3-finger resize always grows to the right/bottom; there is no resize from the
  left/top edge by gesture.
- A claimed touchscreen gesture ends (snaps, glides, stops resizing) 80 ms after its last
  finger lifted, not at once; a new touch within those 80 ms continues it instead of starting
  something new. Before a claim nothing is held back: a flicker before the 8 px of a
  one-finger plane drag ends that touch at the client, and the next fragment needs 8 px again.
- The flicker handling is tuned to one recording of one device (constants above). Slot
  hand-overs are recognised by speed and by disagreement with the other fingers; with a single
  finger only the speed limit applies, and a hand-over to a finger closer than 8 px/ms × the
  frame time passes as movement. A very fast one-finger-anchored pinch (the moving finger
  faster than 48 px per frame) loses those frames.
- 4 vs 3 fingers on the touchscreen is told by the most fingers down at once. The recording
  never shows more than 3 contacts at once (693 frames with 3, none with 4: no phantom
  contacts), but it contains no 4-finger gesture, so whether a real 4-finger swipe on this
  panel reaches 4 before its 16 px decision is unverified; if it does not, it is decided as a
  3-finger gesture. A 5th finger changes nothing.
- The touchscreen workspace switch uses the workspace height as the distance for one
  workspace also for the horizontal swipe.
- Mod + pinch resize scales the size the window had at the start; on a strip the column and
  the window get both (also the height of a lone window in its column was configured in the
  test). The test client does not commit the new size, so only the configures are checked.
- The 3-finger canvas pan zooms when the hand's spread drifts by more than 10 % (it did by
  14 % in the recorded slow drag); the dead zone is unchanged.
- Tested: unit tests (`cargo test -p niri gesture_ext`: swipe classification, claim / swallow
  rules, waiting for and continuing after all fingers up, edge margin and its flicker, peak
  count, dropouts without lost or added movement, slot hand-overs, bridged all-up gaps,
  spread, stale sequences, odd event order); fixture tests (`cargo test -p niri
  ashd_gestures`: canvas pan by vertical 3-finger swipe, 4-finger workspace switch on both
  kinds, strip swipe unchanged, Mod-swipe resize on both kinds, resize when the window
  unmaps, scroll pan over the plane / not over a window / not on a strip, touch 3-finger pan,
  1-finger plane pan vs window and edge, 2-finger plane pinch, 2 fingers on a window,
  strip workspace switch and cancel,
  mode toggle mid-gesture, decision from the peak finger count, continuing across an all-up
  gap and ending on a late touch, the real grace timer through the event loop; 4-finger swipes
  on the touchpad and the touchscreen: a bind fires exactly once per swipe (counted by a
  `set-column-width "+100"` bind), without binds niri's overview follows the fingers, exactly
  as far as they moved, closes again when the swipe is taken back, survives a touch dropout and
  stays as it is when there is nothing to open or close; in the overview, with fingers landing
  one after the other, four fingers close it gradually or with a flick, stay open when taken
  back, fire the bind once, pick no window and leave no scroll behind, while one to three
  fingers and a window drag work as in niri; the horizontal workspace switch;
  Mod + pinch resize on the touchpad (canvas 400 × 300 → 600 × 450 at scale
  1.5, 320 × 240 at 0.8, same on a strip) and the touchscreen per axis (sideways 50 view px:
  400 × 300 → 500 × 300; vertical 40: 400 × 380; diagonal 40 / 40: 480 × 380; a sideways
  pinch with a ±4 px vertical wobble keeps the height; a finger dropping out and returning
  30 px further in another slot adds no jump), a late fourth finger (30 ms after the third,
  after 16 px) still decided as four, a genuine 3-finger swipe decided after the settle time
  with all its movement applied, pinch without Mod over a window does nothing of ours, plane pinch zooms with and
  without Mod, window unmapped mid-pinch on both, and the touchscreen Mod + pinch through
  `on_touch_*` ending niri's touch window move) that call the `State` entry points directly
  or send events through the test input backend (touch, swipe, pinch) and real two-finger
  scroll through the virtual pointer; config parsing of the triggers; and replay tests (`cargo test -p niri ashd_touch_replay`) that send the
  recording through `State::process_input_event` → `on_touch_*` with a touch seat: the slow
  3-finger drag makes exactly one strip scroll and one canvas pan, each fed 103 % of the
  centroid travel (bound 85–115 %), the 1-finger drag (moved off the edge) one plane pan fed
  99 %, a quick flickery horizontal swipe one strip scroll (87 %, bound 70 %), a quick
  vertical swipe with two all-up gaps one workspace switch lasting to its last frame, the
  unmoved 1-finger drag from the edge no pan; no step larger than 64 px; and while a gesture
  runs smithay holds no touch grab any more (the delivered points were cancelled). The
  randomized layout tests with the new op. Not tested: anything on hardware after this fix
  (the fixture is a recording from the device, but nothing has been tried on the laptop
  since), the touchpad `on_gesture_swipe_*` glue, `wl_touch.cancel` reaching a real client
  (the test client has no `wl_touch`; only the smithay grab state is checked), the glide and
  snap feel, and whether 80 ms is enough for other contact losses than the recorded ones.

## Overview

### Zoom that fits the workspaces

Upstream the open overview has the fixed zoom `overview { zoom }` (0.5 by default). Here that is
the largest zoom, and every monitor has its own, so that its workspaces and strips fit:

```text
zoom = min(1 / (1.1 * rows), 1 / widest), between min(0.3, overview.zoom) and overview.zoom
```

- `rows` is the number of workspaces of the monitor, the empty last one included and hidden ones
  not, but at least 2 and at most 3 (each takes 1.1 screen heights with its gap): 0.455 for one or
  two, 0.303 for three. More workspaces scroll, they do not shrink further.
- `widest` is the widest strip in screen widths (columns and the gaps between them), at least 1. A
  canvas counts as one screen, floating windows do not count.
- The zoom is chosen when the overview starts to open, by the key or the gesture, and again when
  workspaces, columns, the output size or the config change. While the overview is on screen it
  changes with the `overview-open-close` animation, never by a jump; `off` makes it immediate.
- It gets no new target on any monitor while a window is dragged, so the places to drop it stay
  where they are (an animation that is running already finishes); it catches up after the drop. Opening the overview in the middle of a drag still
  picks a zoom. A drag and drop between apps does not hold it.
- A dragged window is drawn, hit-tested and dropped at the zoom of the output it is over, so it
  changes size when it crosses to an output with another zoom and stays under the pointer.
- When an output goes away, the monitor that gets its workspaces animates to its new zoom and the
  others keep theirs. A new output has the right zoom from its first frame.

`Monitor::overview_zoom` (with the progress of opening or closing applied) is the only source of
the zoom on screen; there is no `Layout::overview_zoom` any more.

| File | Change |
| --- | --- |
| `src/layout/overview_ext.rs` (new) | `fitted_zoom`, `ZOOM_FLOOR`, `Monitor::refresh_overview_zoom`; `Layout`: refreshing and advancing all monitors, the zoom under a dragged window |
| `src/layout/monitor.rs` | `overview_target_zoom` field; it counts in `are_animations_ongoing`; `workspace_render_idx` uses it |
| `src/layout/mod.rs` | `compute_overview_zoom` takes the monitor's zoom; refresh when opening and in `advance_animations`; callers use the zoom of the monitor they are about |
| `src/layout/canvas.rs` | `AnimatedZoom` (was `MoveZoom`), `animate_to` |
| `src/layout/scrolling.rs` | `strip_width` |
| `src/niri.rs` | `advance_animations` redraws the outputs whose zoom started to change (`Layout::take_overview_redraws`): what changed it may have happened on another output. An added or removed output redraws the other ones, which show other workspaces even if their zoom stays |
| `src/layout/tests/overview.rs`, `src/tests/ashd_overview.rs` (new) | tests (`cargo test -p niri zoom_fits`, `overview_zoom`) |

### The row of workspaces stops at its ends

Upstream the active workspace is always in the middle of the screen, which leaves up to a third of the
screen empty at the first and the last one. Here the row stops like a scrolled list: the gap above the
first workspace (with its label) goes no lower than the top of the screen, the last workspace no higher
than the bottom. A row that is shorter than the screen is in the middle as a whole. So up to three
workspaces are in sight whichever is active, and near an end of a longer row going from one workspace
to the next moves only the focus ring.

- Only the drawing is shifted, in `Monitor::workspaces_render_geo`, and everything that reads it
  follows: hit tests, drops, labels, layers. `workspace_render_idx` is not, so gestures and switches
  count as before. A swipe near an end thus has a dead travel of up to one workspace.
- The shift grows with the progress of opening, so closing lands on the active workspace, and outside
  the overview nothing changes, the rubber band of a workspace swipe included.
- A workspace that is added or removed can now move the whole row. In the overview, also while it
  closes, all of them move to their new places from where they are drawn, with the `window-movement`
  animation. The same goes for reordering them. When whole workspaces come from or go to another
  output, and when the config or a hidden workspace changes, the row may jump.
- A drag near the top or bottom edge scrolls only as far as there is something to see. At an end, or
  with the whole row in sight, the edge zone does nothing, so what is held there over a window or
  a workspace opens it as anywhere else.

| File | Change |
| --- | --- |
| `src/layout/overview_ext.rs` | `Monitor`: `row_shift`, `row_stops`, `row_scroll_range`; `animate_workspace_moves` also while closing; `WorkspaceMove` |
| `src/layout/monitor.rs` | the shift in `workspaces_render_geo`; `add_workspace_at` and `clean_up_workspaces` are animated; the bounds in `dnd_scroll_gesture_scroll` |
| `src/layout/mod.rs` | animates the clean-up after a closed window and the reordering actions |
| `src/layout/tests/overview/row.rs` (new) | tests (`cargo test -p niri overview::row`) |

### The backdrop

`overview { backdrop-color }`, also per output, is the colour behind the workspaces of the open
overview. Upstream it is there all the time and shows as a stripe between the workspaces in a workspace
switch, which is why a theme had to give it the background colour of the workspaces, and then they did
not stand out in the overview. Here it goes from the layout's `background-color` to `backdrop-color` with
the progress of opening, so there is no stripe outside the overview. If the `background-color` is not
opaque, the backdrop keeps its colour as upstream. A named workspace with a `background-color` of its
own does not count.

`Monitor::backdrop_color` blends; `Niri::update_xray_render_elements`, which every drawing starts
with, sets the result for the output, screencasts and xray effects alike. The new
`OutputState::backdrop_color` keeps the colour from the config. Tests: `cargo test -p niri backdrop`.

### Long strips and the working area

With `work-area { clip true }` ("Work area outline and clip") a strip is cut to the working area of its
workspace. In the overview the strip is in sight beside the workspace, so there the area gets wider,
growing with the zoom: as far as the strip reaches, but no further than out of the screen. The clip, the
outline and the corner masks move together. The masks have the colour of the workspace, so there are
none beside it. A strip that fits keeps its area, and so does a canvas, which shows only its view.

`WorkAreaDecor::area_around_strip` (`src/layout/work_area.rs`), `ScrollingSpace::drawn_ends`,
`Workspace::set_beside`, set by `Monitor::update_for_overview_zoom`. Tests: `cargo test -p niri
work_area`.

Known limit: the zoom fits the width of the strip, not where it is. With `center-focused-column
"always"` and the first or last column active, half of a long strip can be off the screen on one side
while the other side is empty.

### The focus ring

The keys of the shell's search field act on the active window, so the ring has to show it:

- While anything of the overview is on the screen, a layer surface with the keyboard does not turn the
  ring to `inactive-color`. Outside the overview it does, as upstream.
- In the overview only the active window of the active workspace has the active colour. Upstream that is
  the active window of every workspace, which is fine where the active workspace is always in the middle.
- The ring gets at least 2 physical px wide on the screen (`RING_WIDTH`), whatever the zoom and the
  scale, growing with the progress of opening. Where it would stick out of the window by more than
  the `gaps` of the layout, it takes the room from its own `gap`. Tile sizes do not change. Its pieces
  overlap by a pixel there: each of them is rounded to pixels after scaling, which left gaps at the
  corners.

Known limit: only the ring gets wider, not the border, which is a part of the size of the window. Where
the ring is off or drawn as the border (`canvas-style "border"`) a thin line is all there is.

| File | Change |
| --- | --- |
| `src/layout/overview_ext.rs` | `Tile::set_ring_zoom`; `Monitor::update_for_overview_zoom`; `Layout`: `update_dragged_ring_zoom`, `is_overview_on_screen`, `is_active` |
| `src/layout/focus_ring.rs` | `set_extra_width` |
| `src/layout/{mod,monitor}.rs` | set the width before the render elements are updated; which workspace has the focus |
| `src/niri.rs` | `refresh_layout`: the layout stays active under a layer surface; redraw when that ends |
| `src/layout/tests/overview/ring.rs` (new), `src/tests/ashd_overview.rs` | tests (`cargo test -p niri ring_`) |

### Neighbours part around the drop place

While a window is dragged in the open overview, the neighbours of the place where it would land move
apart, and the insert hint fills the room:

- Over a gap between workspaces, where a drop makes a new one, the workspaces above go up and the
  ones below go down, `WS_PART` (0.2) of their height further apart in total. Above the first and
  below the last one only one side has something to move. Everything of a workspace moves with it,
  and hit tests go by what is drawn: the gap only grows around the pointer, so its answer stays.
- Over an insert position for a new column, the columns on each side move `COLUMN_PART` (150
  workspace px) away; at the ends of the strip there is only one side. Only the drawing moves, the
  insert positions stay where they were. Dropping into a column, a floating window, a canvas and a
  drag outside the overview part nothing, and neither does a window held over the scratchpad panel,
  by the mouse or by a finger (a drop there hides it).
- From one gap to another the first one closes while the second one opens. All of it moves with the
  `window-movement` animation; `off` makes it immediate.
- After a drop everything goes from where it was drawn to its new place, also when an emptied
  workspace is cleaned up. The new workspace comes out of the middle of the gap.
- If the overview closes during a drag, the partings of workspaces shrink with its progress, so the
  normal screen has none.

The state follows the insert hint, which `Layout::advance_animations` now updates for all outputs.
An output whose neighbours start to move is redrawn even if the dragged window has left it.

Known limits:

- Moving a column with a key across the open gap in the middle of a drag makes it change sides at once.
- What takes a lasting position from the columns while they are parted takes the drawn one, up to
  `COLUMN_PART` off: in the middle of a drag, switching the workspace to a canvas, making a window
  float, or a dialog that opens over a tiled window.

| File | Change |
| --- | --- |
| `src/layout/overview_ext.rs` | `Parting`, `Partings`; `Monitor`: `update_partings`, `workspace_offsets`, `animate_workspace_moves` (after a drop); `Layout`: `update_partings`, `set_interactive_move_captured`, `take_overview_redraws` |
| `src/layout/monitor.rs` | `workspace_partings` and `workspace_moves`, which count in the ongoing animations; `workspaces_render_geo` adds the offsets; `insert_hint_between`; `insert_position` works with all workspaces off screen |
| `src/layout/scrolling.rs` | `part_columns`; render positions, view rects and the insert hint area add the offsets |
| `src/layout/mod.rs` | updates the partings in `advance_animations` |
| `src/niri.rs` | tells the layout when the window is over the scratchpad panel |
| `src/layout/tests/overview.rs`, `src/tests/ashd_overview.rs` | tests (`cargo test -p niri overview`) |

### Workspace labels

```kdl
overview {
    workspace-label {
        // off
        font "JetBrains Mono"
        active-color "#DAD7CF"
        inactive-color "#96938B"
    }
}
```

Off by default; the block turns the labels on, unless it says `off`. The colours above are the
defaults, the default font is `sans`. A size in `font` is ignored. Like the rest of `overview` it is
global, merges over includes and applies at once on a config reload.

Every workspace gets a label in the gap above it, at its left edge: number, name and count of
windows (`02  code  ·  4`, `05  ·  1`, `06  ·  empty`).

- The number is the one that `focus-workspace N` takes, so hidden workspaces do not count and have no
  label. The workspace of a fullscreen window (`fullscreen-workspaces`) has no number; its label is
  `fullscreen`.
- Tiled and floating windows count. A dragged window counts again when it is dropped.
- The text is 13 logical px high at any zoom. The label follows its workspace, fades with the progress
  of opening and closing, and fades out while the gap that it is in opens under a dragged window.
- A text wider than the workspace ends in an ellipsis. It is cut for the width at the zoom that the
  overview is going to, and cropped to the workspace until it gets there, so the text is not
  rasterized again while the zoom changes.
- If the gap (0.1 of the workspace height) in the open overview is lower than the text, on a very small
  output or with a small `overview.zoom`, there are no labels, on the way there either.
- Labels are behind the workspaces, the insert hint and the dragged window, and above the workspace
  shadows and the backdrop. They take no input: a click there is a click on the backdrop.

The rasterized text is kept per workspace in the cache of the canvas title labels (at most 6
textures). A label that changes redraws its output, whatever caused it: setting a workspace name, for
example, does not redraw anything by itself.

| File | Change |
| --- | --- |
| `niri-config/src/misc.rs`, `niri-config/src/lib.rs` | `WorkspaceLabel`, `WorkspaceLabelPart`; `Overview` is no longer `Copy`; tests |
| `src/layout/overview_ext.rs` | `label_text`, `OverviewLabel`; `Monitor`: `update_labels`, `render_workspace_labels` |
| `src/layout/title_bar.rs` | `LabelTextures` split off from `TitleBar::label_element`; a label without a background has no padding |
| `src/layout/workspace.rs`, `src/layout/monitor.rs`, `src/layout/mod.rs` | `overview_label` field; a render element for the labels; the texts are updated in `advance_animations` |
| `src/niri.rs` | draws the labels between the workspaces and their shadows |
| `src/layout/tests/overview.rs`, `src/tests/ashd_overview.rs` | tests (`cargo test -p niri label`) |

### Highlight while searching

The shell's search field dims the windows that do not match, with an action over IPC:

```json
{"Action":{"SetOverviewHighlight":{"ids":[1,2]}}}
```

| `ids` | `niri msg action set-overview-highlight` | |
| --- | --- | --- |
| `[1,2]` | `--ids 1 2` | all windows but these two are dimmed |
| `[]` | `--ids` | nothing matches: all windows are dimmed |
| `null` | (no flag) | no search: nothing is dimmed |

There is no bind for it. Ids without a window are ignored.

- A dimmed window has a quarter of its opacity (`DIMMED_ALPHA`), with its border, focus ring, title
  bar and shadow, in a strip, floating and on a canvas. This multiplies with the opacities it has
  already: a window rule, the opening animation, an interactive move.
- Only the picture changes. Clicks, focus, the pointer, casts of a single window and the window data
  over IPC are the same, and the action does not interrupt touches, unlike the other ones.
- It animates like `overview-open-close`, from where each window is now. A window that stays as it
  was starts no animation.
- The highlight lasts until the next one, or until the overview starts to close, whatever closes it,
  so nothing stays dimmed if the shell dies. It fades while the overview closes, and does not come
  back if the overview opens again before it has closed.
- A window that opens in the meantime is dimmed unless its id is in the list. A dragged window is
  never dimmed; it is again when it is dropped.
- While the overview is closed or closing the action does nothing and is not remembered. While a
  swipe opens it or could still close it, the action works.

A dimmed tile is drawn through an offscreen texture, as one with the opacity of an interactive move
is. A tile that is not dimmed (any more) is drawn as before.

Known limits: a dimmed window has no background effects other than the xray ones while the search lasts
(an offscreen texture has nothing behind it to blur). The tab indicator of a tabbed column stays bright
next to a dimmed window.

| File | Change |
| --- | --- |
| `niri-ipc/src/lib.rs`, `niri-config/src/binds.rs` | the action, at the end of the enum; tests of the JSON |
| `src/input/mod.rs`, `src/input/canvas_actions.rs` | runs the action, without cancelling touches; ids to windows |
| `src/layout/overview_ext.rs` | `DIMMED_ALPHA`, `Dimming`; `Tile`: `dim_to`, `dimming_alpha`, `alpha_offscreen`; `Layout`: `set_overview_highlight`, `update_dimming` |
| `src/layout/tile.rs` | `dimming` field, which counts in `are_animations_ongoing` but not in the transitions (these hold back the pointer focus); its opacity in `render` |
| `src/layout/mod.rs` | `overview_highlight` field; ends in `set_monitors_overview_state`; followed in `advance_animations`; `LayoutElement::Id` is `Eq + Hash` |
| `src/layout/tests/overview.rs`, `src/tests/ashd_overview.rs`, `src/tests/ashd_gestures.rs`, `src/cli.rs` | tests (`cargo test -p niri highlight`) |

## Light on the focused window

Three things for the Lumen desktop, each with its own switch and all **off by default**: a thin frame of
several colours around the focused window, its soft glow in the gaps, and a white beam that runs from
the left edge of the screen through the gaps to the corner of that window. Without the blocks below
nothing is drawn, animated or measured, and tiles render as before.

### Config

```kdl
layout {
    focus-ring { off; }                // the frame does not replace the ring by itself

    focus-frame {                      // the block turns it on; `off` inside turns it off again
        width 1.5                      // px of the screen at any zoom; not rounded to whole pixels
        angle 100                      // degrees as in CSS: 0 is up, 90 to the right
        stop "#9B87F5" at=0            // 1 to 8 colours; without `at` they are spread evenly
        stop "#5B9DFF" at=0.26         // (these five are the default)
        stop "#4FD1B5" at=0.5
        stop "#F2C14E" at=0.75
        stop "#FF6B5B" at=1
        fade top=0.8 bottom=0.28       // opacity at the top and at the bottom edge; default 1 and 1
        light-up { duration-ms 520; curve "cubic-bezier" 0.16 1 0.3 1; } // from left to right

        glow {                         // off without this block
            blur 18                    // standard deviation, as in CSS blur(): reaches three times that
            spread 1
            opacity 0.3
            light-up { duration-ms 700; curve "cubic-bezier" 0.16 1 0.3 1; }
        }
    }

    focus-beam {                       // the block turns it on, with or without the frame
        color "#FFFFFF"
        width 1.25
        opacity 0.75
        glow width=5 blur=3 opacity=0.16
        from "screen"                  // left edge of the output; or "working-area"
        lane 5.5                       // px above the windows; without it the middle of the gap
        bend 3                         // radius of its turns
        ramp 0.85                      // share of the way over which it gets to full brightness
        dim 0.25                       // while a surface of the shell has the keyboard; 0 hides it
        travel { duration-ms 420; curve "cubic-bezier" 0.22 1 0.36 1; }
        fade { duration-ms 280; curve "cubic-bezier" 0.22 1 0.36 1; }
    }
}
```

Except for what the comments say, the values above are the defaults. A theme with a plain frame writes one
`stop`, no `fade`, no `glow` and `focus-beam { off; }`. The blocks are a part of `layout`, so they merge
per output and per named workspace, and a config reload applies them at once. `stop`s of a later block
replace the earlier ones. `animations { off; }` makes the animations immediate.

### Behaviour

- **Frame.** It starts at the window (with its title strip) and grows outwards, so it covers the window
  `border`. That border fades out as the frame lights up, or it would show through where the frame is
  faint. A border that is drawn as a background (`draw-border-with-background`) stays. Half a pixel is
  drawn as a pixel of half the opacity. Rounded corners of the window rule are followed.
- **Glow.** The colours of the frame, blurred. It is under all windows of the strip, the canvas or the
  floating layer, so it shows only in the gaps. The glow of a floating window is over tiled ones.
- **When.** Only the active window of the active output is lit. While a surface of the shell has the
  keyboard the frame is out, at once, as the focus ring goes to its inactive colour. In the overview it
  stays. In a workspace switch the active window of both workspaces is lit.
- **Beam.** Along a lane above the windows, down in the gap before the focused column, and into the top
  left corner of the window, also of a lower one in the column. A window with nothing to the left of it is
  reached by a straight line. It is drawn under the windows of all workspaces, over their background, so
  it is never over a window, also when it crosses one on its way.
- **Movement.** The path is computed from where the window is drawn in the same frame, so it does not lag
  behind scrolling, resizing or the overview. When another window gets the focus the beam goes there in
  `travel`, towards where that window is at each moment. In a workspace switch by a key it goes to where the
  window is going to be; one by a swipe takes the beam along.
- **Rest.** The elements have damage only when a number of them changes, and nothing asks for frames once
  the animations are over.
- **Zoom.** Widths, blur and lane are pixels of the screen in the overview and on a canvas too.

| | frame and glow | beam |
| --- | --- | --- |
| strip, `maximize-column`, tabs | yes | yes |
| canvas, at any zoom | yes | no: there are no gaps |
| floating window over a strip | yes | no |
| fullscreen, maximized to the edges | in the overview in rows | in the overview in rows |
| empty workspace, scratchpad | no | no |
| overview | the active window | from the left edge of the screen |
| dragged window | yes | no |
| several outputs | the active one | the active one |
| `gaps` under 2 | yes | no |

### Limitations

- In the overview and on a zoomed canvas niri rounds the window and the frame to pixels one by one, so an
  edge of the frame there is between 1 and 2 px wide.
- `draw-border-with-background` is on by itself for windows without server-side decorations: under the
  faint lower part of the frame their border shows through.
- niri does not know which surface of the shell is open: `dim` is the same for a popup and the launcher.
- The end of the beam is under the glow, not over it. The glow has at most 15 % there.
- The corners of the glow are the ones of a square window.
- The beam goes under a tab indicator that is in the gap, and under everything else that is drawn there.
- The frame has no window rule of its own.

### Files

| File | Change |
| --- | --- |
| `niri-config/src/focus_light.rs` (new) | `FocusFrame`, `FocusGlow`, `FocusBeam` and their parts, defaults, tests |
| `niri-config/src/{layout,lib}.rs` | `layout.focus_frame`, `layout.focus_beam`; module and re-exports |
| `src/layout/focus_frame.rs` (new) | `FocusFrame` of a tile: lit or not, its animations, the pieces of the frame and the glow |
| `src/layout/beam.rs` (new) | `Route` (the path, pure), `Beam` (travel and fade), `Monitor::update_beam` |
| `src/layout/scrolling/beam_ext.rs` (new) | `ScrollingSpace::beam_anchor`: the window and the column before it as they are drawn |
| `src/render_helpers/light.rs`, `shaders/focus_frame.frag`, `shaders/focus_beam.frag` (new), `shaders/mod.rs` | the render element and its two shaders |
| `src/layout/tile.rs` | `focus_frame` field; opacity of the border; `render_glow`; `opacity` split off from `render` |
| `src/layout/{scrolling,floating}.rs`, `src/layout/mod.rs` | the glow under the windows, also of a dragged one; where the focus is, for the beam |
| `src/layout/monitor.rs` | `beam` field, which counts in the ongoing animations; drawn at the end of `render_workspaces` |
| `src/layout/overview_ext.rs`, `src/layout/focus_ring.rs` | the zoom for the frame; `is_transparent` |
| `src/layout/tests/focus_light.rs`, `src/tests/ashd_focus_light.rs` (new), `src/layout/tests.rs` | tests (`cargo test focus_light`, `cargo test beam`); light in the randomized configs |

## The switcher as a band

The recent-windows switcher (Super+Tab) in the look of the ashd desktop: a band across the middle of the
screen with previews of one height, an icon and the title under each, a frame of light around the chosen
one, and a row of key hints. **Off by default**: without `band {}` the switcher looks and works as
upstream's. Its keys, order, scopes and filters are the same in both looks.

### Config

Lumen:

```kdl
recent-windows {
    previews { max-height 236; max-scale 1; }  // these two are upstream's
    band {                              // the block turns it on; `off` inside turns it off again
        height 400                      // with its lines; in the middle of the screen
        padding 40                      // from the top of the band to the previews
        gap 20                          // between the previews
        background-color "#0A0A0A"
        line-color "#2E2E2E"            // of the band, the previews and the keys
        line-width 1
        scrim-color "#0A0A0AA8"         // over everything else, on all outputs
        font "Geist"                    // family; a size in it is ignored
        key-font "Geist Mono"
        text-color "#808080"
        active-text-color "#FFFFFF"     // title and icon of the chosen window
        key-radius 5                    // corners of the frame around a key; 0 is a rectangle
        icon-cap "round"                // ends of the lines of icons: "round", "butt" or "square"
        icon-join "round"               // their corners: "round" or "miter", which is sharp
        icon "M5 4h14a2 2 0 0 1 2 2v12z" app-id="^kitty$"  // path data of an SVG, box 24 x 24
        icon "M5 5h14v14H5z"            // for all other apps; without it they have none
        key "Tab" "Next"                // hints, as written: they bind nothing
        key "Esc" "Stay here"
        frame {                         // the options of `layout { focus-frame {} }`; none without it
            width 1.5
            fade top=0.8 bottom=0.28
        }
    }
}
```

Ash, the same layout with its accent:

```kdl
recent-windows {
    previews { max-height 236; max-scale 1; }
    band {
        background-color "#111110"
        line-color "#2A2A27"
        scrim-color "#111110A8"
        text-color "#96938B"
        active-text-color "#DAD7CF"
        // icon, key and font as above
        frame { width 1.5; stop "#E0A458"; }
    }
}
```

The defaults are the values of the first block, with the fonts `sans` and `monospace` and without icons
and keys. `app-id` is a regular expression and the first icon that matches counts, those of a later block
before the earlier ones: the list of `overview { rows {} }` can be used as it is. `key`s of a later block
replace the earlier ones. A path that cannot be read is an error of the config. It is drawn as a line 1.6 wide, not
filled. All commands of path data work; other SVG elements have to be written as a path.

`icon-cap` and `icon-join` are `stroke-linecap` and `stroke-linejoin` of an SVG and hold for all icons of
the block. An icon that has to look different says so itself, with one or both:

```kdl
key-radius 0
icon-cap "square"
icon-join "miter"
icon "M3 4h18v16h-18zM3 9h18"                                                // square and sharp
icon "M9 13.5l8-7-5.5 10" app-id="^org.telegram" cap="round" join="round"    // stays round
```

The width of the lines and the corners inside a path are not changed by it: a rounded box needs another path.
All of this is read again with the config, also while the switcher is open.

### Behaviour

- Previews are as high as `max-height`, or less for a window that would be drawn larger than
  `max-scale`, and at most half a screen wide. Lower ones are in the middle of the row. A row that does
  not fit on the screen scrolls, as upstream.
- Previews are drawn with the filter of zoomed-out canvases ("Zoom-out quality"), so that small text in
  them can be read.
- The titles are cut at the width of their preview, with an ellipsis.
- `Delete` closes the chosen window while the band is open, next to the keys that are bound to
  `close-window`. A bind of `Delete` to something that works in the switcher comes first.
- The panel with the scopes is there only if the scope is not "all": the keys A, O, W and S work as
  upstream, and without it nothing would say why windows are missing.
- An urgent window has a line in `active-text-color`. `highlight {}` is for the normal look only.
- **One light at a time.** While the band with a `frame` is on the screen, the `focus-frame` of the
  window is out and the `focus-beam` is dimmed, as under a surface of the shell. They come back when the
  band has faded out. A quick tap, for which the switcher does not show up, changes nothing. The
  normal look and a band without a `frame` leave the light where it is.
- The frame lights up again with every choice, from the left to the right.

### Limitations

- The icons come from the config: niri does not look for desktop files or icon themes.
- The hints do not follow the binds.
- An empty scope or filter shows the band with the keys only.

### Files

| File | Change |
| --- | --- |
| `niri-config/src/switcher_band.rs` (new) | `SwitcherBand`, `BandIcon`, `BandKey`; `IconPath`, a parser of path data; tests |
| `niri-config/src/icon_stroke.rs` (new) | `IconCap`, `IconJoin`, `IconStroke`, for the band and for the rows |
| `niri-config/src/{recent_windows,lib}.rs` | `recent_windows.band`; module |
| `src/ui/mru/band.rs` (new) | `BandLayout` (the places, pure), `BandElements`; the edge and the title of a preview |
| `src/ui/mru.rs` | the band where the looks differ; `strut`, `gap`, `stride` split off; `has_light`; `Delete` |
| `src/layout/mod.rs`, `src/layout/focus_frame.rs`, `src/niri.rs` | `set_light_covered`: the light of the window under the band |
| `src/ui/mru/tests.rs`, `src/tests/ashd_switcher_band.rs` (new) | tests (`cargo test band`, `cargo test light`) |

## Overview in rows

`overview { rows {} }` replaces the vertical row of workspaces of the overview by the layout of the Lumen
design: the strips of all workspaces of an output stand on one screen, in the order of the workspaces, at
one scale, and wrap into the next row like words. Every window has a caption, every workspace a number.
**Off by default**; without the block nothing in "Overview" above changes.

### Layout

The core is one pure function, `rows::place()`: widths of the strips in, one zoom and one place per
workspace out. All sizes but those of the windows are pixels of the screen.

- **Room.** The working area of the output (without panels and struts) less `margins`, which the shell
  needs for its search line at the top and its key hints at the bottom. In the design: x 96 to 1888, y 112
  to 962 of 1920x1080.
- **What a workspace takes.** Its strip: from the first to the last column, and from the top to the bottom
  of the columns. The gaps around the strip do not count. An empty last workspace takes half a column (the
  width of a column of 1/2), and less at the end of a row, down to 72 px: it has to be seen, not to be
  read. Other empty workspaces (`create-workspaces-by-index`, named ones) take 72 px.
- **Empty workspaces in a run.** The design has one empty box, at the end. Empty workspaces that follow each
  other have one box together: it is the one that the user is on, or else the first of them, and has its
  number. A window dropped there goes to that one. The other ones are not shown; `focus-workspace` reaches them.
- **Rows.** Strips are put next to each other with `gap` (48) between them. One that does not fit any more
  starts the next row; a strip is never split. Under each row there is room for the captions: 10 px and a
  line of 20 px for every window of the fullest column of the output. Between rows there is `row-gap` (24).
- **Zoom.** One for the whole output: the largest one, from `max-zoom` (0.46) down in steps of 0.002, at
  which all rows fit into the height and the widest strip into the width. All of it is in the middle of the
  room vertically, and starts at its left edge.
- **Too many.** The zoom goes no lower than 0.08. What does not fit then, scrolls: the row of the aimed
  window is always in sight. At 0.08 that takes several dozens of workspaces.
- **When it changes.** Widths, windows, workspaces, the config and the output size make a new layout. Then
  everything goes from where it is drawn to its new place, zoom included, in `overview-open-close`. Under a
  dragged window the layout does not change, or the places to drop it would move away; it catches up after
  the drop. Scrolling a strip is no change: a strip stands still whichever column is active.

### How it is drawn

A workspace is still drawn as a whole, at a position and with a zoom (`Monitor::workspaces_render_geo`,
`overview_zoom`): only the position is another one, so that the first column is where the strip starts. All
that is built on it (live windows, dragging, animations, dimming, casts) goes on working. What is different
is that the rectangles of the workspaces overlap, so nothing is culled by them, and hit tests go by the
cells, not by them.

- **Captions**: 13 px, one line of 20 px per window, under its column, the first window on top: icon,
  title, an ellipsis at the width of the window less 8 px. The aimed one is white. More than 5 windows in a
  column: the last line says how many more there are. Without icons on the whole output if any window is
  narrower than 124 px. Floating windows of a strip are listed under the column that they are over.
- **Icons** are paths of 24x24 as in an SVG, from the config, by app id. The compositor has no icons of its
  own; without a match there is a plain window.
- **Numbers**: 12 px monospace, left of the first caption, the number that `focus-workspace N` takes.
- **Filter**: the windows are drawn with the filter of zoomed-out canvases ("Zoom-out quality"), or small
  text would lose its strokes. `canvas { smooth-zoom-out false; }` turns it off here too.
- **Outline**: a line of 1 px around every window. The own border of the windows is scaled down to nothing.
  Not around the aimed window, which has the frame.
- **Empty workspaces**: a box with a thin line and "Drop a window here". White, with a brighter line, under
  the pointer and under a dragged window, and when the user is on it and no window is aimed: then there is no
  frame and no beam, and Enter stays there. The number of the one that the user is on is always white.
- **Backdrop**: the plain `backdrop-color`. The background, the wallpaper and the bottom layer of the
  workspaces stay where they are and fade into it. There are no workspace shadows and labels.

### The aim

In the design the frame and the beam are at the window where Enter goes, which is not always the window
with the focus. That is the *aim*:

- It starts at the focused window and is there as long as nothing moves it. When the focus changes in the
  meantime by any other way, it goes there.
- Arrows move it: left and right through all windows in reading order, around the ends; up and down to the
  nearest window in that direction, in the column or in another row.
- The pointer moves it when it enters a window. One that lies still does not.
- A search (`set-overview-highlight`) moves it to the first window that matches, in reading order, and
  it stays within those; without a match there is no aim. The end of the search puts it back.
- Enter, a click and a tap focus the window and close the overview. Escape and a click on the backdrop
  close it, and the focus stays where it was.
- An action that works on the focused window (close, move, resize, ...) works on the aimed one while the
  overview is open: that gets the focus first.
- The frame and the glow are on the aimed window, the beam runs from the left edge of the screen 9 px above
  the row of the window and down before it, as on the desktop. To the first window of a row it is straight.
  Not on a canvas, to a floating window and without an aim.
- The focus ring follows the aim too, for a theme without the frame.

### Input

| | in rows | as upstream |
| --- | --- | --- |
| Left, Right, Up, Down | move the aim | focus column, window or workspace |
| Enter | focuses the aimed window and closes | closes |
| Escape | closes | closes |
| pointer over a window | aims at it | - |
| click, tap on a window | goes there | the same |
| click, tap on an empty workspace | goes there | the same |
| click on the backdrop | closes | nothing |
| click in a hot corner that is on | nothing: the corner has just opened the overview | nothing |
| wheel, touchpad with two fingers, or three to the side | moves the aim in steps | workspace, strip |
| touchpad with three fingers up, down | the same as four | workspace |
| left button and drag, long press and drag | moves the window | the same |
| right button and drag, one finger and drag | nothing: there is nothing to scroll | strip, workspace |
| four fingers up, down | open and close with the fingers | the same |

Three fingers up and down on the touchpad do what four do because it does not always tell them apart: libinput
leaves out a finger that it takes for a resting thumb, the lowest one if it comes late or lags behind, as in a
hand that moves down. Every touchpad gesture in the open overview has a line in the log (`debug`) with the
number of fingers and what was decided.

Known gap: libinput may also call a swipe a pinch, if two of the fingers do not start in the same direction. The
overview does nothing with a pinch, so such a swipe is lost, in rows and without them. The log has a line for it.

Dropping: the strip under the pointer takes the window, between its columns or in one of them, and its
columns part as before. Beside the strips it is the nearest one, so there is no place without an answer.
The empty box takes it as the first window of a new workspace. There are no places between the strips where a
drop would insert a workspace: 48 px are taken by the numbers and by the hint before the first column.

### In and out

Every window goes in a straight line from its place on the desktop to its place in the row and changes its
size on the way, with the progress of `overview-open-close`, so it follows four fingers too. For that the
position and the zoom of a workspace are both mixed linearly between the desktop and the row. The active
workspace is over the other ones on the way. Captions, outlines and numbers fade in at their windows over the
last 30 %: they are drawn over all windows, and before that windows cross each other. On the way out to another workspace or column, the windows go
straight to where they are going to be: a workspace switch or a scroll of the strip that starts together with
the closing is not animated by itself.

### Special workspaces

- **Several outputs**: each has its own rows, zoom and margins. There is one aim. Arrows stay on its output.
- **Canvas**: a cell as large as a screen with what the canvas shows now, cut off at its edges, with an
  outline. One caption for the active window and the number of windows. Arrows stop there once.
- **Fullscreen**: a workspace of a fullscreen window has a cell as high as the screen, so that it is the
  highest of its row; it has no number, as elsewhere.
- **Hidden** workspaces are not there.
- **Tabs**: one window is in sight, all of them have captions, and arrows stop at the visible one.
- **Floating windows** stand over the strip where they are over it now. If they stick out, the cell gets
  wider.

### Config

```kdl
overview {
    backdrop-color "#0A0A0A"           // the background of the desktop; `zoom` and `workspace-label` do nothing
    rows {                             // the block turns it on; `off` inside turns it off again
        max-zoom 0.46
        margins left=32 right=32 top=112 bottom=66   // from the working area, struts included
        gap 48                         // between strips
        row-gap 24                     // between the captions of a row and the next one

        font "Geist"                   // default "sans"; sizes in fonts are ignored
        number-font "Geist Mono"       // default "monospace"
        color "#A1A1A1"                // captions
        active-color "#FFFFFF"         // the aimed caption, a match, a lit empty workspace
        number-color "#808080"         // numbers, the text and the lit line of an empty workspace
        outline-color "#2E2E2E"        // the line around a window
        empty-color "#222222"          // the line around an empty workspace
        empty-text "Drop a window here"

        icon-cap "round"               // these two and `cap`, `join` of an icon as in the band of the switcher
        icon-join "round"
        icon "M5 4h14a2 2 0 0 1 2 2v12a2 2 0 0 1 -2 2h-14z" app-id="^kitty$"   // any number of them
    }
}
```

What the comments do not say is the default. It is global, like the rest of `overview`; blocks of later
includes merge, and their icons come first. The way takes the time of `animations { overview-open-close }`; in
the design `duration-ms 420` with `curve "cubic-bezier" 0.22 1 0.36 1`.

A window without an icon of its own gets a plain window with rounded corners. To replace it, write a last icon
for every app: `icon "M3 4h18v16h-18zM3 9h18" app-id=""`.

### IPC

| Action | |
| --- | --- |
| `{"MoveOverviewAim":{"direction":"Left"}}` | `Left`, `Right`, `Up`, `Down`; also a bind: `move-overview-aim "left"` |
| `{"SetOverviewAim":{"id":7}}` | aims at a window; `null` puts the aim back |
| `{"ConfirmOverview":{}}` | goes to the aimed window; also a bind. Without rows it is `CloseOverview` |
| `{"SetOverviewHighlight":{"ids":[7,2],"query":"zen"}}` | `query` is new and may be left out: it is underlined in the captions |

The event `{"OverviewAimChanged":{"id":7}}` tells where the aim is, however it got there; `null` when there is
none and when the overview closes. `overview-state` has it as `aim`. Without rows it is always `null`.

For the shell: with an empty query arrows are `MoveOverviewAim` and Enter is `ConfirmOverview`. Actions without an
`id` (`CloseWindow`, `MoveColumnLeft`, ...) work on the aimed window. A shell that chooses among matches by itself
has to say so with `SetOverviewAim`, or the frame is on another window than the one it goes to.

### Limitations

- The frame is scaled with its window, see "Light on the focused window": its edges are 1 or 2 px wide.
- Colours of captions change at once, not in the 180 ms of the design.
- Nothing scrolls by hand if there is too much for the least zoom, only with the aim. A drag cannot reach what is
  out of sight then.
- A drop between two strips does not make a workspace there. The last, empty one can be dropped on.
- A floating window jumps over the strip in the rows when another column gets the focus: its place is the one
  over what the desktop would show.
- What a canvas shows is cut off at its cell, and it shows what it shows on the desktop. A match that is out of its
  sight is dimmed or not without anybody seeing it.
- `block-out-from` windows have no caption in casts and screen captures.
- The insert hint before the first column covers the number of the workspace.

### Files

| File | Change |
| --- | --- |
| `niri-config/src/overview_rows.rs` (new), `misc.rs`, `lib.rs`, `binds.rs` | `OverviewRows`; the new actions |
| `niri-ipc/src/{lib,state}.rs`, `src/ipc/{server,client}.rs` | actions, `OverviewDirection`, `OverviewAimChanged`, `aim`, `query` |
| `src/layout/rows/place.rs` (new) | `place`, `scroll_to`, `next_window`: pure functions |
| `src/layout/rows.rs` (new) | `Rows` of a monitor: places, cells, windows, their animations, beam; `Layout`: the aim |
| `src/layout/rows/draw.rs` (new) | outlines, captions, numbers, boxes; the backdrop over the background |
| `src/render_helpers/caption.rs` (new) | text with an icon and a marked match as a texture, SVG paths |
| `src/input/rows_ext.rs` (new) | keys, steps of the wheel and the touchpad, pointer, what works on the aimed window |
| `src/layout/scrolling/rows_ext.rs` (new) | columns of a strip; when its start jumps |
| `src/layout/{monitor,overview_ext,beam,mod}.rs` | positions, hits, drops and moves between workspaces in rows |
| `src/layout/{tile,scrolling,floating,workspace}.rs` | `Tile::aimed`: the light is on the aimed tile |
| `src/niri.rs` | one background under the backdrop |
| `src/input/{mod,gesture_ext,touch_overview_grab,canvas_actions}.rs` | calls into `rows_ext` |
| `src/layout/tests/overview/in_rows.rs`, `src/tests/ashd_rows.rs` (new), `src/layout/tests.rs` | tests (`cargo test rows`); rows in the randomized tests |

## Light, band and rows together

There is one light at a time, whatever is open:

| | frame and glow | beam |
| --- | --- | --- |
| desktop | the focused window | to it |
| a surface of the shell has the keyboard | none | dimmed |
| band of the switcher over the desktop | the choice in the band | dimmed, to the focused window |
| overview in rows, also with the shell's search field | the aimed window | to it |
| a search without a match | none | none |
| overview in rows from an empty workspace, nothing aimed | none; its box is lit | none |
| band over the overview in rows | the choice in the band | dimmed, to the aimed window |
| a window is dragged | the dragged window | none |

- The band is over everything, so it wins. Under it the aim stays where it is, with its white caption and an
  outline like the other windows: the pointer does not move it, a search or `SetOverviewAim` over IPC does. The keys belong to the band.
- A choice in the band focuses that window and closes the overview in rows, as Enter and a click there do.
  Escape closes only the band, and the light goes back to the aim. The vertical overview stays open after a
  choice, as upstream.
- The band starts from the last used windows, not from the aim.
- An overview that opens under the band (over IPC: the keys and gestures for it do not work then) gets its
  light when the band has faded out.
- The light is the one of `focus-frame`. A band without a `frame` covers nothing.

Tests: `src/tests/ashd_together.rs` (`cargo test together`).
