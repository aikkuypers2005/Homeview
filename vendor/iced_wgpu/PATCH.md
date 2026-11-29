# Homeview patch to iced_wgpu 0.13.5

This directory is a copy of `iced_wgpu` 0.13.5 from crates.io with two additions: custom
primitives can read the frame drawn so far, and `homeview --bench` can measure every frame.
Homeview uses the first for snapshots, fades and blur.
The workspace selects this copy through `[patch.crates-io]` in the root `Cargo.toml`.

To move to a newer `iced_wgpu`, copy the new release here and re-apply the changes below.
Every changed place is marked with a comment that starts with `// Homeview:`.

| File | Change |
|---|---|
| `src/frame.rs` | New. `FrameSource` (the frame as a bind group), `update`, and `window_frames_readable()`. |
| `src/lib.rs` | `pub mod frame;` and, in `Renderer::present`, a call to `frame::update` before `prepare`. |
| `src/engine.rs` | New field `frame_readable` on `Engine`, default `false`. |
| `src/window/compositor.rs` | New field `surface_readable` on `Compositor`. `configure_surface` asks for `TEXTURE_BINDING` when the surface supports it (and the environment variable `HOMEVIEW_NO_FRAME_READ` is not set) and records the answer. `present` and `screenshot` set `engine.frame_readable` before drawing. `request` uses `wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits())` as the fallback (instead of 2048px `downlevel_defaults()` alone, which cannot configure a 2560x1440 surface on Pi 4 V3D 4.2), logs the granted limits request and `max_texture_dimension_2d`, and supports the `HOMEVIEW_LIMITS=pi4` CI test switch to skip `Limits::default()` and cap 1D/2D texture dimensions at 4096. |
| `src/shader/quad.wgsl` | `distance_alg` draws corners with Apple's continuous curve (a superellipse that starts up to 1.528 radii back from the corner) instead of a quarter circle. Pills and circles are unchanged. This affects every rounded panel, button and border the renderer draws. |
| `src/bench.rs` | New. Measuring for `homeview --bench`: per presented frame, the time in each phase, the render passes begun (by kind), the draw calls and the uploads recorded, plus the adapter and surface in use. Off unless `bench::enable()` is called; off, each call is one relaxed atomic load. Changes nothing that is drawn. |
| `src/lib.rs` | `pub mod bench;`. `Renderer::prepare` times text (with the text viewport update), quads, meshes, images and primitives; `Renderer::present` times `render` (encoding); `render` counts each `begin_render_pass` with `bench::pass_named(kind)` ("iced first", "iced after meshes", "iced after primitives"). |
| `src/window/compositor.rs` | (measuring) `present` times `get_current_texture`, `Engine::submit` and `frame.present()`, then closes the frame record with `bench::presented()`. With `bench::enable_gpu_sync()` (only `homeview --bench --gpu-sync`) it also waits after submit for that submission to finish (`device.poll(WaitForSubmissionIndex)`) and records the wait as the frame's chip time. `request` notes the adapter name, driver and backend; `configure_surface` notes size, format, present mode and readability (`bench::set_adapter`, `bench::set_surface`). |
| `src/quad/solid.rs`, `src/quad/gradient.rs`, `src/image/mod.rs`, `src/triangle.rs`, `src/triangle/msaa.rs`, `src/color.rs`, `src/text.rs` | (measuring) `bench::draw()` before each draw call (one per glyphon `render`), and `bench::pass_named(kind)` before each `begin_render_pass` in `triangle.rs`, `triangle/msaa.rs` and `color.rs`. |
| `src/buffer.rs`, `src/quad.rs`, `src/image/mod.rs`, `src/image/atlas.rs`, `src/triangle/msaa.rs` | (measuring) `bench::upload()` before each staging-belt `write_buffer` and each atlas `copy_buffer_to_texture` / `copy_texture_to_texture`: on V3D 4.2 each is a job of its own. |
| `src/passbench.rs` | New. The hidden pass price measurement: when the environment variable `HOMEVIEW_PASS_BENCH` names a file (read once, when the compositor is made), every presented frame gets extra passes of one kind, in timed segments with a baseline between each two, and the V3D job counters (`gpu_stats`) are written per segment; the program exits when the list is done. `HOMEVIEW_PASS_BENCH_SECS` shortens the segments for a trial. Without the variable nothing runs. |
| `src/lib.rs` | `mod passbench;`. |
| `src/quad.rs` | `Pipeline::prepared_layers()`, so the pass measurement can prepare one quad layer after the renderer's own. |
| `src/window/compositor.rs` | (pass measurement) New field `pass_bench`, made in `request`; `present` lets it add its passes after the frame and before `Engine::submit`. `configure_surface` logs whether frames can be read. |
| `src/triangle.rs`, `src/lib.rs` | Meshes without edge smoothing are drawn inside the frame's open render pass: `triangle::Pipeline::draws_in_frame_pass()` (true when there is no MSAA blit) and `render_in_pass()`, which records exactly the draws, pipelines and scissors `render` records in a pass of its own; `Renderer::render` uses it instead of ending the pass, drawing the meshes in a pass of their own and opening a new one. Same place in each layer's order (after quads, before primitives, images and text). With edge smoothing (MSAA) nothing changes. `Pipeline::render` and the MSAA blit now borrow the pipeline immutably (they never changed it). |
| `src/primitive.rs` | Three provided methods on `Primitive`, all doing nothing by default, so a primitive behaves as before until it opts in: `draws_in_pass()` (false), `draw(storage, render_pass, clip_bounds)` to draw inside the frame's open pass instead of `render`, and `encode_before(encoder, storage)` for offscreen work recorded before the frame's first pass. |
| `src/lib.rs` | `Renderer::render` first lists what each layer draws (`Step`, `Part`) in iced's order (quads, meshes, primitives, images, text), then records it: `encode_before` for every primitive that is drawn this frame, then the passes on the frame. The first pass is always opened (it clears); after a pass is ended for meshes with MSAA or for a primitive's `render`, a new pass is opened only when something follows that draws into it. Primitives that say `draws_in_pass` are drawn with `draw` in the open pass at their place in the order. Layer order, clip bounds, counters and skipped layers are exactly as before. |

Nothing else differs. Without a readable frame (Direct3D 12 and OpenGL in wgpu 0.19) the
`FrameSource` carries no bind group and Homeview falls back to effects that do not need it.
