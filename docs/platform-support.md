# Platform Support

GUIC supports macOS, Windows, and Linux. See the [installation guide](installation.md)
for platform requirements.

## Continuous integration

| Runner | Checks |
| --- | --- |
| macOS | Workspace library tests and CLI/build-helper tests |
| Windows | Workspace library tests, CLI/build-helper and sidecar cleanup tests, and packaging example builds |
| Ubuntu | Workspace tests, formatting, strict full/minimal rustdoc, documentation examples, and theme schema |

The [CI workflow](../.github/workflows/ci.yml) defines the exact commands.

## Linux

Follow the [Linux installation instructions](installation.md#linux) for native
dependencies. Native applications can use X11 or Wayland. The Wayland backend
requires a compositor that advertises `wl_seat` version 5 or later. For headless
tests, use Xvfb or a Wayland compositor with a virtual input seat.

The WebView example requires X11 or XWayland. See
[WebView host integration](webview.md#linux-example) for details.
