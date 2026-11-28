# Homeview patch to iced_wgpu 0.13.5

This directory is a copy of `iced_wgpu` 0.13.5 from crates.io with one addition: custom
primitives can read the frame drawn so far. Homeview uses that for snapshots, fades and blur.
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

Nothing else differs. Without a readable frame (Direct3D 12 and OpenGL in wgpu 0.19) the
`FrameSource` carries no bind group and Homeview falls back to effects that do not need it.
