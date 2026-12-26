# GUIC

[![Crates.io](https://img.shields.io/crates/v/guic.svg)](https://crates.io/crates/guic)
[![License](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](https://github.com/foctal/guic/blob/main/LICENSE)

GUIC is a Rust toolkit for native desktop applications on macOS, Windows, and
Linux. It provides controls, themes, charts, and desktop integration on top of
[`guic-gpui`](https://crates.io/crates/guic-gpui).

## Installation

Use Rust 1.95 or later and install the [platform dependencies](https://github.com/foctal/guic/blob/main/docs/installation.md).

```toml
[dependencies]
guic = "0.8.0"
```

## Quick Start

```rust,no_run
use guic::gpui::{self, AppContext as _, ParentElement as _, div};
use guic::prelude::*;

struct AppView;

impl Render for AppView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().child(Button::new("Hello, GUIC"))
    }
}

fn main() {
    guic::application().run(|cx: &mut gpui::App| {
        guic::open_window(cx, Default::default(), |_, cx| cx.new(|_| AppView))
            .expect("failed to open window");
    });
}
```

Run the component gallery:

```bash
cargo run -p guic-sample-component-gallery
```

## Features

The default features include components, icons, assets, native services, and
the application backend. Enable `charts`, `editor`, `webview`, `data-table`,
`diff`, `tree`, `dock`, `markdown`, or `updater` as needed.

## Documentation

- [Getting started](https://github.com/foctal/guic/blob/main/docs/getting-started.md)
- [Platform support](https://github.com/foctal/guic/blob/main/docs/platform-support.md)
- [API stability](https://github.com/foctal/guic/blob/main/docs/api-stability.md)
- [Components and feature flags](https://github.com/foctal/guic/blob/main/docs/components.md)
- [Theming](https://github.com/foctal/guic/blob/main/docs/theming.md)
- [Crates and architecture](https://github.com/foctal/guic/blob/main/docs/architecture.md)
- [Building and packaging applications with cargo-guic](https://github.com/foctal/guic/blob/main/docs/cargo-guic.md)

## License

Licensed under Apache-2.0. The `guic-packager` crate family
retains its upstream Apache-2.0 OR MIT licensing.
