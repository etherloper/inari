# Inari patch to gpui 0.2.2

Upstream: crates.io `gpui` 0.2.2 (Apache-2.0), used through `[patch.crates-io]` in
Inari's Cargo.toml.

Single change in `src/platform/windows/directx_renderer.rs`, `create_blend_state`:

    DestBlendAlpha = D3D11_BLEND_ONE  ->  DestBlendAlpha = D3D11_BLEND_INV_SRC_ALPHA

Inari draws its interface with a transparent window background over mpv's video window,
and DirectComposition shows the video through wherever the interface's alpha is below one.
Upstream adds each layer's alpha to what is already there, so a few translucent layers
stacked up (the dim, a shadow, the frosted fill of a button) reach full alpha and hide the
video: the frosted controls came out solid grey. With `INV_SRC_ALPHA` the alpha channel
composites like the colour does ("over"), as newer GPUI releases do.

When bumping gpui, copy the new crate version here and reapply this one line, or drop the
patch once the release has the fix. The line is marked `INARI PATCH`.

Also, in `src/taffy.rs` line 312, `0.0` and `1.0` became `0.0_f32` and `1.0_f32`: a vendored
crate builds with lints on, and these literals warn on current Rust (no change in behaviour).
