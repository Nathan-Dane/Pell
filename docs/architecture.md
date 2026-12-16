# How Pell fits together

The workspace establishes ownership before the first desktop build. Most
packages are intentionally just boundaries. See [decision 1](decisions/0001-desktop.md).

| Package group | Responsibility |
| --- | --- |
| document, storage | Revisioned content and undo, file identity, conflict checks and local draft durability |
| actions, mcp | One command and query model, permission-scoped transport |
| settings, layout, navigation | Versioned TOML preferences, contextual shortcuts, sparse island overrides and source anchors |
| design, ui, views | Portable tokens, reusable GPUI controls and application-specific presentation |
| platform | Activation, window geometry and native capabilities |
| apps/desktop, apps/gallery | Product composition and isolated production control examples |
| formats/core, families, adapters | Format identity, shared semantics and dialect defaults |

## Changes have one owner

A pane owns selection, scroll and filters. A session owns original bytes,
revision and history. Map semantic targets to source, validate revision and
authority, apply a single undo group and notify typed subscribers. Drop
stale results. Save through storage after rechecking disk identity. Never
rewrite a file to change views. Keep recovery separate from saved state.

A control accepts state and emits intent. Keyboard, menus and authorized
MCP clients use shared actions. Consent stays human-controlled. Keep
shortcuts customizable and detect context conflicts. The gallery should
exercise keyboard focus, screen readers, long labels, high contrast, reduced
motion, narrow layouts and opaque fallback. Externalize English strings from
the first control. Add Danish, Polish and Japanese as editing stabilizes.

## Extend a format

Use one adapter package per format and group equivalent extensions together.
Start from CSV or TSV. Supply Cargo.toml, format.toml, README.md, src/lib.rs,
tests/contract.rs and a synthetic fixtures/sample file. Register the allowed
edges in tools/xtask. The initial checker recognizes tabular hints only.
Add shared behavior and tests at the family level before enabling new capabilities.
Keep disk writes, independent undo and UI out of adapters.

## Pull request gates

Direct workspace edges and GPUI imports are checked by cargo xtask architecture.
Review indirect third-party dependencies, build scripts and licensing separately.
CI checks local guide links and artwork, then runs Rust checks on code changes.
Scheduled verification exercises all hosts. See [performance](performance.md).
