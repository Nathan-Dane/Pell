<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/pell-dark.svg">
    <img src="assets/pell-light.svg" alt="Pell" width="216">
  </picture>
</p>

<p align="center"><strong>Open a file. Catch a thought.</strong></p>

Pell is a **pre-alpha desktop notepad** for Windows, macOS and Linux.
Write a note, switch between files without losing your place, or inspect a
file that contains bytes you cannot safely edit as text.

## Try it from source

Follow the [platform setup](CONTRIBUTING.md#first-ten-minutes), then run
one of these commands from the repository root.

```sh
cargo run --locked -p pell-desktop
cargo run --locked -p pell-desktop -- path/to/note.txt
```

Start with a disposable note. **Save work you want to keep.** Unsaved tabs
live in the current window and there is no crash recovery.

## What works today

- Edit eligible UTF-8 files up to **128 KiB**, including any leading byte
  order mark. Larger files and raw bytes open for read-only inspection.
- Move between tabs, jump to headings, and undo or redo edits in each note.
- Save to a new name or update a checked file. If the file changed on disk,
  compare versions and keep the draft open.

Complete, safe CSV and TSV files within the edit limit open in
[Table](docs/guide.md#read-a-csv-or-tsv-table) when Pell can identify the
columns. Formatted JSON and rendered Markdown are future directions.
The desktop has no external MCP server.

## Find your way

| I want to… | Start here |
| --- | --- |
| Use Pell or understand a save warning | [Desktop guide](docs/guide.md) |
| Build, run the gallery or submit a change | [Contributing](CONTRIBUTING.md) |
| Trace a behavior to code and tests | [Implementation trails](docs/trails.md) · [Agent instructions](AGENTS.md) |
| Understand ownership and design decisions | [Architecture](docs/architecture.md) · [Desktop decision](docs/decisions/0001-desktop.md) |
| Evaluate responsiveness | [Performance review](docs/performance.md) |
| Report sensitive data loss or a vulnerability | [Private reporting](SECURITY.md) |

See [governance](GOVERNANCE.md), [community expectations](CODE_OF_CONDUCT.md)
and [licensing](LICENSE).
