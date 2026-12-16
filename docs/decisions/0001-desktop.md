# 1. Rust and GPUI for desktop

Accepted. Windows, macOS and Linux are first-release targets. Use a single
Rust workspace with the stock GPUI and gpui_platform versions pinned in
Cargo.toml. The pins enter Cargo.lock when the native host consumes them.

An editor embedded in a widget could own its text and history. That would
complicate source preservation, multiple views and MCP parity. Keep those
contracts portable and put rendering behind the desktop boundary.

Verify native activation, input composition, assistive technology and frame
presentation on every target. Native background materials and card effects
need independent fallbacks. Revisit integration choices if any platform
cannot meet the input, accessibility or file-safety contract.
