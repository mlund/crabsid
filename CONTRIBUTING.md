# Contributing to CrabSID

Bug reports and pull requests are welcome. For playback bugs, include the CrabSID version, operating system, tune and subsong, and what you expected to hear. Name the collection and path if you played it from a collection.

## Human review and AI assistance

Every change needs human review and approval before merging. AI tools may help write or review a change.

- Read and understand everything you submit. Be ready to explain it and verify that it works.
- Treat AI review as advice. Authors and maintainers remain responsible for reviewing changes and deciding what to merge.
- Disclose substantial AI-written work in the pull request.
- Write issues and reviews in your own words. Clearly label any AI-generated text you quote.

## Before opening a pull request

- Run `cargo fmt --all --check`, `cargo clippy --locked --workspace --all-targets -- -D warnings`, and `cargo test --locked --workspace`.
- Put finding and loading music in `crates/retro-catalog`, which must also work in a browser: no threads, files or networks of its own. So far it has HVSC, Modland, UnExoticA and folders of SID files; `crates/crabsid-core` still uses its own code for UnExoticA.
- Put playback, browsing and playlists in `crates/crabsid-core`, and anything about the terminal in `src`.
- Test new behavior. For a bug fix, add a test that fails before the fix.
- Follow the existing MIT license header in new Rust source files.
