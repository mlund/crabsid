# retro-catalog

Finds and loads music for old computers, wherever it is kept. So far that means C64 tunes from the [High Voltage SID Collection](https://www.hvsc.c64.org) (HVSC) and your users' own folders, and Amiga tunes from [Modland](https://modland.com) and [UnExoticA](https://www.exotica.org.uk/wiki/UnExoticA).

- **One search** covers all sources, by path, title, author, release, and HVSC's notes.
- **Identical files are one tune**, whatever they are called. A local copy saves the download.
- **Works offline** with what was kept from earlier runs.
- **Takes other archives:** describe the `Layout` of one that publishes a list of its files. Tunes may need several files, such as samples.
- **Opens archives:** UnExoticA keeps the music of each game in an LHA file. A search finds those, and `open` shows what is in one. You supply a function that tells music from other files.
- **Runs anywhere**, including in a browser: files, network, and storage are left to the program that uses it.

```rust
use retro_catalog::{Catalog, Host, Query, Source};

async fn play_first(host: impl Host) -> std::io::Result<()> {
    let mut catalog = Catalog::new(host);
    for source in [
        Source::hvsc("https://example.org/HVSC/C64Music"),
        Source::files("/home/me/Music"),
    ] {
        let id = catalog.add(source);
        catalog.prepare(&id, false).await?;
    }
    if let Some(found) = catalog.search(&Query::new("hubbard commando"), 10)
        && let Some(tune) = found.tunes.first()
    {
        let file = catalog.load(&tune.id).await?;
        println!("{}: {} bytes from {}", tune.title, file.bytes.len(), file.origin);
    }
    Ok(())
}
```

You provide the `Host`, with four functions: `download`, `kept`, `keep`, and `list`. For an example and the details, run `cargo doc -p retro-catalog --open`.

UnExoticA's server only speaks FTP to programs, so in a browser it takes a mirror. Its list of archives is bundled, and from 9 December 2026.

The interface may still change, so the crate is not on crates.io yet. It was made for [CrabSID](https://github.com/mlund/crabsid).

License: MIT
