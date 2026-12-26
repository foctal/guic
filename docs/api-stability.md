# API Stability

See the [changelog](../CHANGELOG.md) for API changes and migration guidance.
If your application depends on GPUI directly, use the exact runtime versions
listed in the [installation guide](installation.md#explicit-runtime-dependencies).

## Patch release compatibility

Starting with 0.6.0, patch releases preserve the documented core, token,
component, chart, asset, icon, macro, and native integration APIs and feature
names. Additive capabilities use new methods or opt-in features. Bug fixes may
change behavior that contradicted the documentation. A source-breaking change
requires a minor release and migration guidance.

The [editor](components/code-editor.md) and [WebView](webview.md) integrations
remain experimental. Check their guides for current limitations.

## Persistence

Documented persistence schemas remain readable throughout each minor release
series. Version 0.7 continues to read the documented 0.6 schemas.
Writers introducing a new schema version must preserve a reader or explicit
migration for the previous version. Undocumented internal structures are not
persistence formats.

## Component behavior

Controlled components emit callbacks and the application supplies the next state.
Callbacks run on the GPUI application thread unless documented otherwise.
See [component behavior](component-behavior.md) for layout and focus conventions.

See [Accessibility](accessibility.md) for the `accessible` extension and
compatibility with the original `accessibility` method.
