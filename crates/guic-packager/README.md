# guic-packager

Native application packaging for GUIC, maintained as a fork of
[cargo-packager](https://github.com/crabnebula-dev/cargo-packager).

The library produces macOS app bundles and DMGs, Windows NSIS and WiX installers,
and Linux Debian, AppImage, and Pacman packages. `cargo-guic` uses this library;
applications normally use `cargo guic build` or `cargo guic bundle`.

The standalone `guic-packager` executable is enabled by the `cli` feature. It
accepts `Packager.toml`, `packager.json`, and Cargo's `package.metadata.packager`.
Existing `CARGO_PACKAGER_*` environment variables and package formats are retained.

```sh
cargo run -p guic-packager -- --help
```

Use `signer generate --path <file>` to save a key pair. Without a path the
command prints both keys, including the private key. Quiet mode requires a path.

For Rust 1.95, install the CLI with `cargo install guic-packager --locked`.
Library consumers using Cargo resolver 2 may need to select a compatible
`cargo-platform` version with `cargo update -p cargo-platform --precise 0.3.3`.
Resolver 3 prefers versions compatible with the project's `rust-version`.

Library users can disable default features and select `rustls-tls` or `native-tls`.
The `schema` feature exposes JSON Schema support for configuration types.
Generate the checked-in schema with:

```sh
cargo run -p guic-packager --example schema --features schema > crates/guic-packager/schema.json
```

Related crates are `guic-packager-updater`, `guic-packager-utils`, and
`guic-packager-resource-resolver`. Their initial fork version is `0.1.0`,
independent of upstream versions. Types from these crates and upstream crates
are distinct; use one family consistently.

See [UPSTREAM.md](UPSTREAM.md) for provenance. The original Apache-2.0 OR MIT
licensing and copyright notices are retained.

Include `THIRD-PARTY-LICENSES.txt` with binary distributions containing the
certificate data dependencies.
