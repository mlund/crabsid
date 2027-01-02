# CrabSID

[![Release](https://img.shields.io/github/v/release/mlund/crabsid)](https://github.com/mlund/crabsid/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/mlund/crabsid/total)](https://github.com/mlund/crabsid/releases)
[![Test](https://github.com/mlund/crabsid/actions/workflows/test.yml/badge.svg?branch=master)](https://github.com/mlund/crabsid/actions/workflows/test.yml)
[![License](https://img.shields.io/github/license/mlund/crabsid)](LICENSE-GPL)

Play C64 SID and Amiga music in your terminal.

## Get started

Download and extract a [release for Windows, macOS, or Linux](https://github.com/mlund/crabsid/releases/latest). Open a terminal in the extracted folder. In Windows PowerShell, use `.\crabsid.exe` in place of `./crabsid`.

```sh
./crabsid                  # Play your saved playlist and browse collections
./crabsid music.sid        # Play a local SID file
./crabsid mod.title        # Play a local Amiga module
./crabsid -l mylist.m3u     # Open a different playlist
./crabsid --music ~/SIDs    # Search your own SID files along with HVSC
```

<img width="800" alt="CrabSID terminal player with voice meters, scopes, and a collection browser" src="https://github.com/user-attachments/assets/e496456b-5052-46b0-9340-f498795074ff" />

## Features

- **C64 playback** for PSID and supported RSID tunes, including 2SID and 3SID files with up to nine voices. PAL and NTSC timing follows the file, and you can switch between 6581 and 8580 chip models during playback.
- **Stereo Amiga playback** for ProTracker, AHX, Future Player, and many other formats.
- **HVSC browser and search** for the High Voltage SID Collection. Find any tune by words from its path, title, or artist.
- **Modland browser and search** for nearly 100,000 Amiga tunes, sorted by format and composer. Combine words from both to find a tune in [Modland](https://modland.com), as in `huelsbeck turrican`. Only formats that CrabSID plays are shown.
- **UnExoticA browser and search** for Amiga game and demo music. Find tunes in [UnExoticA](https://www.exotica.org.uk/wiki/UnExoticA) by words from the name of the game and the composer, as in `monkey huelsbeck`.
- **Your own SID folders.** Search them together with HVSC, by path or by the title, author, and release in each file. A tune that is in both shows up once and plays without a download.
- **Local files and M3U playlists.** Browse music in your home folder and save playlists with file paths and URLs.
- **Background downloads and offline playback.** Keep listening while something loads. HVSC folders, downloaded HVSC and Modland tunes, and the UnExoticA archives of played tunes are cached.
- **Subsong navigation and auto-advance.** Jump directly to a subsong or move through them in order. HVSC song lengths determine when to advance if available.
- **Scopes, meters, and themes.** Oscilloscopes show SID envelopes and Amiga waveforms. Press `v` for VU meters, or neither, and pick a color scheme such as C64, Dracula, or Gruvbox.

## Playback and browsing

| Key | Action |
| --- | --- |
| `Tab`, `Shift` + `Tab` | Go to the next or previous panel: sources, columns, and list. Thick lines show where you are |
| `↑` / `↓`, `Enter` | Move, and open the selection |
| `b` | Show or hide the columns for format, author, and album |
| `←` / `→`, letters | In the columns: go to the next column, or jump to a name |
| `Home`, `*` | In a column: back to *All*. `*` clears all columns, also from the list |
| `Page Up` / `Page Down` | Move a page; `fn` + `↑` / `↓` on a Mac |
| `/` | Search all ticked sources by path, title, or artist. Press it again to change the search |
| `Esc` | Stop waiting for a download or close search |
| `x`, `Enter` | In the side column: tick or untick a source, or show only that one |
| `v` | Show oscilloscopes, VU meters, or neither |
| `o`, `O` | Sort by album, author, title, format, length, or source, or turn the order around |
| `Space`, `+` / `-` | Pause or resume, or change subsong |
| `a` | Add the current subsong to the playlist |
| `m` | Use the mouse in CrabSID, or leave it to the terminal |
| `h`, `q` | Show all controls, or quit after a question |

**Mouse.** Click a tune, a name, or a source to select it, and double-click to open it, as with `Enter`. Click the box of a source to tick it, and a heading of the list to sort: once, the other way around, and not at all. The heading of a column brings back *All*. The wheel scrolls what is under the pointer and leaves the selection alone; the next key brings you back to it. To select text in the terminal meanwhile, hold `Option` in iTerm or `Shift` in many others, or press `m`.

Tick the sources you want to browse and search, such as HVSC and Modland. All their tunes show in one list, each tune once. *Album* is the game or demo that a tune belongs to, if known, so sorting by it keeps them together. A tune that Modland and UnExoticA both have comes from Modland, where it is a smaller download, and from UnExoticA if that fails. Only *Local files* keeps its folders. The music plays on whatever you tick, and CrabSID remembers your choice when you quit. CrabSID starts with the sources, or with the playlist if you hid the columns. Move to *Playlist* below the sources to see it in the list. A source with `…` is still loading, and one with `!` has a problem: move to it, and the bottom line tells what it is. *Local files* can be browsed, but not searched.

The columns above the list narrow it down, as in iTunes. Pick a format, and *Author* has only those who used it; pick an author, and *Album* has only theirs. *All* is everything, and *(none)* the tunes of which it is not known. Type the start of a name to jump to it; after a second, you can type another. Letters are no other keys there, so leave with `Tab` first to quit, for example. The line below the list tells what you picked, and how many tunes of all are left. A search that finds nothing by your pick shows *All* instead, and the pick is back when you close the search. Folders of *Local files* only show when all columns are at *All*. CrabSID remembers whether you hid the columns.

Sorting applies to the list on screen, and the music goes on in the order you see. An arrow marks the column. After the last choice, `o` brings back the original order. A saved playlist always keeps its own order.

Press `r` to refresh the HVSC and Modland indexes, and to look for changes in your own SID folders. Downloaded tunes stay, but those from Modland are downloaded again the next time you play them, as they may have been corrected; without a network, the old ones play. Use `--hvsc-url file:///path/to/HVSC/C64Music` with a local HVSC copy, whose `DOCUMENTS` folder is needed for searching, titles, and song lengths.

Name your own folders with `--music FOLDER`, once for each. Each becomes a collection, where only files called `.sid` show; others still play from *Local files*. CrabSID remembers the folders, and what is in them, until you name others. The first start reads every SID file, and later ones only what has changed. Linked files and folders inside are left out, so name the place they lead to instead. If something cannot be read, search results say so below the list.

The window decides what fits. The columns need 68 columns and 20 lines; in smaller windows, the list has everything. Meters and scopes need 76 columns, and narrow lists leave out the source first, then the format, the album, and the author. Below 50 columns, the side column and the list take turns. Scopes are for up to nine voices and need more lines the more there are, so the meters may show instead. An Amiga has four channels, and tunes with seven voices mix some of them into one.

Some RSID tunes require hardware features CrabSID does not emulate.

If an Amiga file is missing from *Local files*, try opening it from the command line or a playlist. Unpack local archives first and keep companion sample files beside the module, such as `smpl.title` beside `mdat.title`.

Use `--song 3` to start at subsong 3, which is an error if the tune has fewer. A subsong saved in a playlist is only a hint: if the tune lacks it, the default one plays. Files on the command line are added to the playlist, which goes on from the first of them. Use `--no-tui` to play one subsong with text output. In the interactive player, `--playtime` sets the fallback duration when no song length is known (180 seconds by default). Run `crabsid --help` for all options.

## License

The application is [GPL-3.0-or-later](LICENSE-GPL) and individual source files are [MIT-licensed](LICENSE-MIT). The bundled Amiga players carry [their own licenses](https://github.com/mlund/uade-rs/blob/master/COPYING.uade).

## Development

See [CONTRIBUTING.md](CONTRIBUTING.md) for checks and rules on AI-assisted contributions.

To install from source, use a stable Rust toolchain. On Debian or Ubuntu, install `pkg-config` and `libasound2-dev` first.

```sh
cargo install --locked --git https://github.com/mlund/crabsid
```

### Architecture

```mermaid
flowchart TB
    CLI["CLI startup"] -->|"explicit file or text mode"| Player
    CLI -->|"text-mode playlist lookup"| Collections
    CLI -->|"interactive playlist startup"| TUI
    TUI["Terminal UI · ratatui"] <-->|"choices and what to load next"| Sequencer
    Sequencer["Sequencer · playlist, order, and timing"] <-->|"controls and playback state"| Player
    TUI <-->|"requests and results"| Browser
    Browser --> Tasks["Background tasks · folder, tune, and index loads"]
    Browser -->|"search, labels, and song lengths"| Collections
    Tasks --> Collections["Collections · HVSC, Modland, UnExoticA, SID folders, local files"]
    Collections <-->|"remote entries and indexes"| Cache["Disk cache"]
    Player --> Formats["Format registry"]
    Formats --> SID["C64 · mos6502 and residfp"]
    Formats --> Amiga["Amiga · uade-rs"]
    Audio["Audio callback · cpal"] -->|"pulls stereo frames"| Player
```

The SID engine uses a minimal KERNAL stub and CIA1 Timer A. It omits VIC raster IRQs, CIA2 NMIs, LORAM and CHAREN banking, and CIA Timer B, TOD, serial, and keyboard I/O. The optional `c64` and `amiga` Cargo features are both enabled by default.
