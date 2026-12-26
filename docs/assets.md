# Assets

`FileAssetSource` implements GPUI's `AssetSource` for local files. Relative paths
resolve against the source directory. Absolute paths, parent components, and
symbolic links can point outside it. Use trusted paths and manifests.

`AssetManifest` associates keys with paths and asset types. Register individual
files with `register`, a flat directory with `register_directory`, or a tree with
`register_directory_recursive`. Use `register_directory_inferred` to infer types
from extensions. Load a packaged manifest with `register_manifest_json` or
`register_manifest_file`.

See the [assets example](../examples/assets_demo/src/main.rs).
