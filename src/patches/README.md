# Patched dependencies

Crates copied from crates.io with one change each, applied through the
workspace's `[patch.crates-io]`. Each is the published version the
`Cargo.lock` names, so an upgrade is: copy the new version in, re-apply
the change, and read it again.

## i-slint-renderer-skia 1.18.1

Text on a 1x Windows screen read soft and grey (jub0t/concat#278). Three
changes, all marked `Concat:` in the source:

- `itemrenderer.rs`, `draw_glyph_run`: glyphs are positioned on whole
  pixels when the window's scale factor is under 1.5. Slint always asks
  Skia for subpixel positioning, which on a 1x screen lands stems between
  pixels and the text reads blurred. On a high-density screen the subpixel
  positions stay, where they are worth their spacing. The edging is LCD
  where the canvas's top layer names a subpixel order and greyscale
  everywhere else. Not LCD everywhere: on a surface with no order Skia
  derives greyscale from LCD rendering, which on macOS turns on CoreText's
  font smoothing and draws text heavier.
- `wgpu_30_surface/dx12.rs`, `system_text_props`, and its caller
  `make_swapchain_surface`: the Windows window's surface carries the
  desk's ClearType settings (on or off, RGB or BGR), so its text is drawn
  with ClearType as the system's own is. A texture rendered to stays
  greyscale.
- `itemrenderer.rs`, `create_layer_target`: a layer's surface is created with
  default props, so text in a transparent, cached layer is greyscale
  rather than inheriting the window's subpixel order.

And one for Android, marked the same way:

- `lib.rs`, `default_wgpu_30` and `android_wgpu_30_or_opengl_surface_factory`:
  Slint's Android backend asks for the wgpu surface by name once a wgpu
  feature is on, and wgpu on Android is Vulkan alone, so a phone with no
  Vulkan driver wgpu can use got no window and the app closed as it
  opened. On Android the wgpu surface is tried first and OpenGL ES after
  it, the way `create_default_surface` falls back on every other platform.

Nothing else differs from the published crate.

## whisper-rs-sys 0.15.0

whisper.cpp's Rust build. The published build script builds whisper and
ggml as static libraries only, so ggml's CPU kernels are compiled for one
instruction set: AVX2 crashed Sandy and Ivy Bridge machines at launch
(jub0t/concat#193), and AVX alone made transcription some eight times
slower everywhere else (#388). One change, marked `Concat:` in `build.rs`:

- `GGML_BACKEND_DL=ON` in the environment builds whisper, ggml and
  ggml-base as shared libraries and every backend as a module ggml loads
  at run time, links the three libraries rather than the static archives,
  and copies the runtime files into the profile directory for `cargo run`.
  With `GGML_CPU_ALL_VARIANTS=ON` the CPU backend is one module per x86_64
  generation, and ggml loads the best one the CPU can run; concat-speech's
  `cpu_backend` tells it where to look. build-app.yml turns both on for the
  x86_64 Windows and Linux bundles. Unset, the build is the published one.
- Komunta: `GGML_VULKAN=ON` beside it adds ggml's Vulkan backend as one
  more module, `ggml-vulkan.dll`, which ggml loads only where the driver's
  `vulkan-1.dll` and a graphics card are there; build-app.yml turns it on
  for the x86_64 Windows bundle, with the Vulkan SDK installed to build it.
  On MSVC that build runs under Ninja: the Vulkan backend configures its
  shader generator as a project of its own mid-build, and under the Visual
  Studio generator that inner configure found no compiler.
- Komunta: `whisper.cpp/src/whisper.cpp`, marked `Komunta:`, keeps in the
  state what the encoder last ran on - the mel, the offset and the audio
  context - and `whisper_full` does not encode a window again when that
  output is already there. The montage's analysis detects a clip's
  language on a state and then transcribes on that same state; on the
  processor the encoder is most of a large model's time, and the second
  encoding was some thirty seconds a clip. The build script watches
  `whisper.cpp` and copies it over again when a file changes: the
  published one copied it once, so a cached build never saw a change.
- Komunta: on MSVC the module build also links the baseline CPU module's
  import library (`ggml-cpu-x64.lib` with the variants), found in CMake's
  build tree. whisper-rs's `SystemInfo` calls `ggml_cpu_has_*`, which only
  the CPU modules hold; the shipped build's LTO drops that unused code, but
  a build without LTO (the `quick` profile) failed to link. MSVC imports
  only what is still referred to, so the shipped binary does not change.
- Komunta: running out of memory is an error and not a crash, marked
  `Komunta:` in `whisper.cpp/ggml/src/ggml-backend.cpp` and
  `whisper.cpp/src/whisper.cpp`. ggml's scheduler ignored a graph it could
  not reserve and wrote through a null buffer; the model and VAD loaders
  ignored a buffer they did not get; and the way out of a failed load freed
  a batch that was never set and, in `whisper_full_with_state`, a state
  that belongs to the caller. Each took the app down with another program
  filling the graphics card. They now fail, and `escucha.rs` and
  `transcribe.rs` go on on the processor or say what is missing.

And the copy is smaller than the published crate: ggml's GPU backends that
no build compiles (CANN, CUDA, Hexagon, HIP, MUSA, OpenCL, RPC, SYCL,
WebGPU, zDNN, ZenDNN) are left out of `whisper.cpp/ggml/src`, so the
crate's `cuda`, `hipblas` and `intel-sycl` features no longer build;
Vulkan's folder is the published one but for one line, marked `Komunta:`
in its CMakeLists.txt: the shader generator is built in a short folder,
since the default one put its compiler checks past Windows' 260-character
path limit. CMake only enters a backend's folder
when that backend is turned on. `Cargo.lock` and the crate's registry
metadata files are left out too. Nothing else differs from the published
crate.
