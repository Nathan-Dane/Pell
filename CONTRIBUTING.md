# Contributing to Pell

Start with a small example of something you want to do in a file. We welcome
reproductions, documentation, accessibility feedback and code. Use synthetic
examples that you have permission to share. See [security](SECURITY.md) for private reports.

## First ten minutes

Install [rustup](https://rustup.rs/) and a native linker. Use Xcode Command
Line Tools on macOS, MSVC Build Tools with Windows SDK on Windows or
build-essential on Ubuntu. From the repository root run

```sh
cargo xtask doctor
cargo test --locked -p pell-format-csv --test contract
```

Rustup installs the pinned compiler, rustfmt and Clippy. Doctor checks Cargo
and package ownership. For the native examples use Xcode with the Metal
toolchain, MSVC with the Windows SDK shader compiler, or the Linux packages
listed in [CI](.github/workflows/verify.yml).

```sh
cargo run --locked -p pell-desktop
cargo run --locked -p pell-desktop -- formats/adapters/csv/fixtures/sample.csv
cargo run --locked -p pell-gallery
```

With no argument, type into an untitled note. Try Save (Ctrl+S or ⌘S)
with a new name. Choose Open…, type and save again. Edit
the file separately on disk and try Save. Compare the versions, cancel
and check that the external edit and your draft both survive. Use Save As
(Ctrl+Shift+S or ⇧⌘S) to choose a different, disposable file. Cancel
replacement in Pell, verify the file is unchanged, then repeat and confirm.
Use temporary examples for these checks.

Pass a path or use + → Open… to edit a writable UTF-8 note up to 128 KiB.
Open a second note, switch back with Ctrl+Tab, and check that Undo still works.
Reopen the first file to check it activates its existing tab. Check Files,
Recent and the outline of a Markdown note. Close with Ctrl+W or ⌘W.
Use raw or larger files to check read-only inspection. Scroll in both axes
to the pane edges behind the floating controls. On a file larger than 128 KiB,
try Next and Previous with Space or Enter. Check the byte offsets. Pages
containing raw bytes show quoted text and separate hexadecimal rows. Try an
empty file and a missing path to compare their messages. Reopen after changes.
The reader keeps the original handle and checks length and modification time
between reads. These checks cannot detect every concurrent edit.

In the gallery, compare both themes, tab between controls and activate them
with Space or Enter. Undo is intentionally disabled in the gallery.

Try reading [the CSV fixture](formats/adapters/csv/fixtures/sample.csv).
The leading zero and quoted comma should survive future cell edits. CSV and
TSV currently provide hints only. See [architecture](docs/architecture.md)
before extending a format.

## Submit a change

1. Small fixes and documentation can go straight to a PR. For larger work,
   discuss the outcome first and claim a Ready issue. Open a draft early.
2. Fork and branch from main with a name like fix/csv-quoted-field.
3. Keep changes focused. Include a regression case or explain how to
   reproduce a native behavior. Update the relevant guide.
4. Format with `cargo fmt --all`. Review your diff, commit and push.
   Run the relevant package test alongside CI. Use `cargo xtask architecture`
   for ownership changes and `cargo xtask check` for workspace linting.
5. Explain what changed, how to verify it and what remains uncertain.
   Include keyboard and accessibility evidence for controls and before/after
   measurements for input, rendering or startup changes.

You are responsible for understanding submitted changes, including generated
code. Keep commit text about the work. Preserve authorship and legal credits.
Submit only material you can license under the applicable [project terms](LICENSE).

Read [governance](GOVERNANCE.md) and the [code of conduct](CODE_OF_CONDUCT.md).
