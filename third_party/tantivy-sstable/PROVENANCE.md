# Tantivy SSTable distribution notice

Both Cargo workspaces use the published [tantivy-sstable 0.27](https://crates.io/crates/tantivy-sstable/0.27.0) with Zstd 0.14. This directory retains the MIT [license](LICENSE) for the CLI runtime and desktop bundle. Their packaging steps copy it to `TANTIVY_SSTABLE_LICENSE`.

The previous local backport used tantivy-sstable 0.3.0 with Zstd 0.14. The [compatibility test](../../crates/knowledge/tests/sstable_compat.rs) checks all 4,096 entries of a [fixture](../../crates/knowledge/tests/data/legacy-zstd-013.md) generated before that backport.
