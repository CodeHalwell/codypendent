# SQLite driver

This is the [published SQLx SQLite 0.9.1 driver](https://crates.io/crates/sqlx-sqlite/0.9.1), from [upstream commit 30f4eae](https://github.com/launchbadge/sqlx/tree/30f4eae0793ecaafbf6808623c84ff57e8001222/sqlx-sqlite). Archive SHA-256 is `88b6b78a34ddcb1db4046d462db8f79cee811019d7297b99fca8fac5de26672e`. Sources and licences are unchanged apart from trailing whitespace.

The manifest uses `libsqlite3-sys 0.41.0` to keep SQLite 3.55 in both workspaces. Remove the patch once upstream accepts that binding or newer. [SQLite advisory](https://rustsec.org/advisories/RUSTSEC-2026-0459.html)
