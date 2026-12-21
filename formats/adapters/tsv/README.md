# TSV

The [adapter](src/lib.rs) associates `.tsv` with the `tsv` format ID and
a tab delimiter. Desktop uses the extension as a hint. It opens source
text and does not parse records or provide a cell editor.

The [fixture](fixtures/sample.tsv) contains `0042` and a quoted field with
an embedded tab. Keep the leading zeros and the literal delimiter intact.
Check the [contract](tests/contract.rs) from the repository root with
`cargo test --locked -p pell-format-tsv --test contract`.

Keep shared behavior in the [tabular family](../../families/tabular/src/lib.rs).
See [extension rules](../../../docs/architecture.md#extend-a-format).
