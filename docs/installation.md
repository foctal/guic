# Installation

GUIC requires Rust 1.95 or newer. Add the toolkit to the application manifest:

```toml
[dependencies]
guic = "0.7.0"
```

The default `application` feature selects the native platform backend.
`guic::gpui` re-exports the matching runtime; import it as `gpui` when using
GPUI action macros or derives. `guic::application()` creates the application,
and `guic::open_window(cx, options, builder)` initializes GUIC and wraps the
content entity in `Root`. See the [quick start](../README.md#quick-start) and
[hello-world example](../examples/hello_world/src/main.rs).

With `default-features = false`, enable `application` for the backend helper
and select the component and subsystem features your application needs.
Applications can also supply a platform backend and construct `Root` themselves.

## Source checkouts

Replace the `guic` dependency with a local path or a pinned Git revision:

```toml
guic = { git = "https://github.com/foctal/guic", rev = "<commit>" }
```

## Explicit runtime dependencies

Use `guic::gpui` unless you need a direct dependency. If you import either
runtime crate directly, match the exact version used by GUIC. Types from
different GPUI versions are incompatible.

This source tree uses the following pins. For GUIC 0.7.0 from crates.io, use
`=0.7.0` for both crates instead. See [API stability](api-stability.md).

```toml
[dependencies]
gpui = { package = "guic-gpui", version = "=0.8.0" }

[target.'cfg(target_os = "linux")'.dependencies]
gpui_platform = { package = "guic-gpui-platform", version = "=0.8.0", features = ["font-kit", "x11", "wayland", "runtime_shaders"] }

[target.'cfg(target_os = "macos")'.dependencies]
gpui_platform = { package = "guic-gpui-platform", version = "=0.8.0", features = ["font-kit"] }

[target.'cfg(target_os = "windows")'.dependencies]
gpui_platform = { package = "guic-gpui-platform", version = "=0.8.0" }
```

## macOS

Install Xcode with the Metal toolchain for the default backend.

## Windows

Use the MSVC Rust toolchain and Windows SDK. Release builds need the shader
compiler `fxc.exe`. Set `GPUI_FXC_PATH` if the SDK installation is not detected.

## Linux

The workspace helper installs the native packages needed by GPUI and the
optional WebView integration:

```bash
./scripts/install-linux-deps.sh
```

Use `./scripts/install-linux-deps.sh --minimal` to omit GTK and WebKit development packages.
Applications that do not enable the `webview` feature do not need WebKit at
runtime. See [Platform Support](platform-support.md) for platform limitations
and CI coverage.
