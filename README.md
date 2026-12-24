# CrabSID

[![Release](https://img.shields.io/github/v/release/mlund/crabsid)](https://github.com/mlund/crabsid/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/mlund/crabsid/total)](https://github.com/mlund/crabsid/releases)
[![License](https://img.shields.io/github/license/mlund/crabsid)](LICENSE)

A TUI and command-line player for C64 SID and Amiga music. Written in Rust and emulates the MOS 6502 CPU and MOS 6581/8580 SID chip using ReSid. Supports multi-SID tunes with 2-3 chips for 6-9 voice playback. Amiga music is played by the original Amiga players from [UADE](https://zakalwe.fi/uade/), on an emulated Amiga.

<img width="800" alt="Image" src="https://github.com/user-attachments/assets/e496456b-5052-46b0-9340-f498795074ff" />

## Features

- 🎵 **PSID & RSID Playback** — Frame-driven PSID, CIA-driven PSID, and RSID files with IRQ-vector dispatch via a minimal KERNAL stub
- 🔊 **Multi-SID Support** — 2SID and 3SID tunes (PSID v3+) with 6-9 voices
- 🎛️ **Dual Chip Emulation** — MOS 6581 and MOS 8580 SID chip support
- ⚙️ **MOS 6502 CPU** — Full emulation with illegal opcodes
- 🔁 **CIA1 Timer A** — Cycle-accurate, drives interrupt-based playback
- 🌍 **PAL/NTSC Timing** — Auto-detection from file headers
- ⏭️ **Multi-Song Navigation** — Prev/next subsong controls
- 🌐 **HVSC Browser** — Browse and stream directly from the High Voltage SID Collection
- 🔍 **HVSC Search** — Search across 50,000+ SID files by path, title, or artist
- 🕹️ **Amiga Music** — ProTracker, AHX, Future Player and many more formats, in stereo
- 🗃️ **UnExoticA Browser** — Browse, search and play the Amiga game and demo music of [UnExoticA](https://www.exotica.org.uk/wiki/UnExoticA)
- ⏱️ **Songlengths** — Auto-advances using HVSC song duration database
- 📁 **Local Files** — Browse the music in your home folder
- ⏳ **Background Downloads** — Keep listening and browsing while something loads, or choose something else instead
- 💾 **Offline** — Played HVSC tunes, visited folders and opened UnExoticA archives are kept for next time, or use a local HVSC copy with `file://` URLs
- 📋 **Playlist Support** — M3U playlists with local files and URLs
- 🖥️ **Terminal UI** — Powered by ratatui
  - 📊 VU meters for every voice
  - 〰️ Oscilloscopes showing SID envelopes and Amiga waveforms
  - 🔄 Real-time chip model switching (per-SID for multi-SID tunes)
  - 🎨 Color schemes (C64, Dracula, Monokai, Gruvbox, and more)
- 🦀 **Written in pure Rust** with shameless use of coding agents

## Installation

### Pre-built Binaries

Download from [Releases](https://github.com/mlund/crabsid/releases/latest):

| Platform | Architecture  | Download                                                                                                               |
|----------|---------------|------------------------------------------------------------------------------------------------------------------------|
| Windows  | x86_64        | [crabsid-windows-x86_64.zip](https://github.com/mlund/crabsid/releases/latest/download/crabsid-windows-x86_64.zip)     |
| macOS    | Apple Silicon | [crabsid-macos-aarch64.tar.gz](https://github.com/mlund/crabsid/releases/latest/download/crabsid-macos-aarch64.tar.gz) |
| macOS    | Intel         | [crabsid-macos-x86_64.tar.gz](https://github.com/mlund/crabsid/releases/latest/download/crabsid-macos-x86_64.tar.gz)   |
| Linux    | x86_64        | [crabsid-linux-x86_64.tar.gz](https://github.com/mlund/crabsid/releases/latest/download/crabsid-linux-x86_64.tar.gz)   |
| Linux    | ARM64         | [crabsid-linux-aarch64.tar.gz](https://github.com/mlund/crabsid/releases/latest/download/crabsid-linux-aarch64.tar.gz) |

### Build from Source

Requires the [Rust toolchain](https://rust-lang.org/tools/install/).

```bash
# Debian/Ubuntu need ALSA development libraries
sudo apt install pkg-config libasound2-dev

# Install latest from GitHub
cargo install --git https://github.com/mlund/crabsid
```

## Usage

```bash
crabsid                          # Start with your playlist
crabsid music.sid                # Play file and add to playlist
crabsid music.sid --song 3       # Play subsong 3
crabsid mod.title                # Play Amiga music
crabsid music.sid --chip 8580    # Force 8580 chip emulation
crabsid -l mylist.m3u            # Load playlist
crabsid --no-tui music.sid       # Headless mode
crabsid --hvsc-url file:///path/to/HVSC/C64Music  # Use local HVSC
```

## Keyboard Controls

### Player
| Key     | Action                           |
|---------|----------------------------------|
| `Space` | Pause/Resume                     |
| `1-9`   | Jump to subsong 1-9              |
| `+/-`   | Next/previous subsong            |
| `s`     | Cycle SID chip model (6581/8580); no effect on Amiga music |
| `c`     | Color scheme picker              |
| `a`     | Add current song to playlist     |

### Browser
| Key              | Action                           |
|------------------|----------------------------------|
| `Tab`            | Switch between Playlist and Collections |
| `Up/Down`        | Navigate                         |
| `Enter`          | Play file / Enter directory      |
| `Left/Backspace` | Go up / Remove from playlist     |
| `/`              | Search HVSC and UnExoticA (Esc to cancel) |
| `Esc`            | Stop waiting for a download / Close the search |
| `r`              | Download HVSC titles, song lengths and tunes afresh |

### General
| Key   | Action    |
|-------|-----------|
| `h/?` | Show help |
| `q`   | Quit      |

## Options

| Option                  | Description                                          |
|-------------------------|------------------------------------------------------|
| `-s, --song <N>`        | Subsong number to play (default: from file)          |
| `-c, --chip <MODEL>`    | SID chip: 6581 or 8580 (default: from file)          |
| `-l, --playlist <FILE>` | Load M3U playlist                                    |
| `--hvsc-url <URL>`      | HVSC mirror URL or local path (file://)              |
| `--playtime <SECS>`     | Max song duration before auto-advance (default: 180) |
| `--no-tui`              | Disable TUI, simple text output                      |

## Amiga Music

Amiga files play from *UnExoticA*, *Local files*, playlists and the command line.

- *UnExoticA* has about 1,900 archives of game and demo music, sorted by composer. Opening one downloads it, usually in a second or two; the largest take half a minute. It is then kept for next time.
- The list of archives comes with crabsid, so browsing and searching work offline. Audio tracks from game CDs are left out.
- Files in an UnExoticA archive that only their suffix makes music, such as `title.fp`, are in a folder of their own, *Perhaps music*. Most are instruments and do not play.
- UnExoticA asks that you download from one of its mirrors if you want all of it.

- *Local files* shows those that are recognised by their content or by a name such as `fp.title`. Others, such as `title.fp`, still open from the command line or a playlist.
- Some formats keep their samples in a second file, such as `smpl.title` for `mdat.title`. Keep both in the same folder.
- Archives and packed files of your own must be unpacked first. Packed files inside UnExoticA's archives are not shown.
- Song lengths are not known, so every tune stops after `--playtime` (3 minutes unless you set it), if it has not ended by then.
- Large modules from the first, 15-sample trackers are not shown in *Local files*, but still open.

## Limitations

The SID emulator covers all frame-driven and CIA-driven PSID tunes, and the CIA1-Timer-A subset of RSID files (≈80% of the RSID corpus).
Tunes that need anything else are skipped with a clear error.

Out of scope today:

- **VIC raster IRQ** (`$D012` / `$D019` / `$D01A`) — tunes that sync playback to specific raster lines (common in demoscene SIDs).
- **CIA2 NMI** (`$DD0D`) — used by sample/digi tunes and some demos.
- **Full KERNAL ROM** — only the 8KB IRQ-trampoline stub is provided. Tunes that `JSR` into KERNAL routines beyond `$FF48`/`$EA31` (character output, file I/O, math) hit an `RTS` no-op.
- **LORAM / CHAREN banking** — only HIRAM is wired up; BASIC ROM and CHARROM stay banked out.
- **CIA Timer B, TOD, serial, keyboard ports** — stubbed; reads return floating bus, writes are accepted but have no effect.

## License

The `crabsid` crate is licensed under the GNU General Public License v3.0 due to its dependency on `residfp-rs`.
Individual source files are MIT licensed.
The Amiga players from UADE, which are built into the program, have licenses of their own: see [COPYING.uade](https://github.com/mlund/uade-rs/blob/master/COPYING.uade).

## Architecture

```mermaid
flowchart TB
    subgraph Input
        CLI[CLI args]
        SID[Music file]
        M3U[.m3u playlist]
        HVSC[(HVSC online<br/>or a local copy)]
        UNEXOTICA[(UnExoticA online)]
        LOCAL[(Local files)]
    end

    subgraph Core["SID Engine"]
        CPU[MOS 6502 CPU<br/>mos6502]
        MEM[C64 Memory<br/>64KB RAM + KERNAL stub]
        SIDCHIP[SID Chips 1-3<br/>resid-rs]
        CIA[CIA1 Timer A<br/>IRQ source]
        CPU <--> MEM
        MEM <--> SIDCHIP
        MEM <--> CIA
        CIA -.IRQ.-> CPU
    end

    AMIGA[Amiga Engine<br/>UADE's players on a 68020 + Paula]

    PLAYER[Player<br/>pause, errors, silence]
    ENGINE{{Engine interface<br/>stereo audio, tune info, voices}}
    PLAYER --> ENGINE
    ENGINE --> Core
    ENGINE --> AMIGA

    subgraph Audio["Audio Thread (cpal callback)"]
        AUDIO[cpal stream]
    end

    subgraph UI["TUI · ratatui"]
        APP[App State]
        VU[VU Meters]
        SCOPE[Oscilloscopes]
        BROWSER[Collections Browser]
        PLAYLIST[Playlist Browser]
        APP --> VU
        APP --> SCOPE
        APP --> BROWSER
        APP --> PLAYLIST
    end

    CLI --> PLAYER
    SID --> PLAYER
    M3U --> PLAYLIST
    COLLECTION{{Collection interface<br/>folders, tunes, search, song lengths}}
    HVSC --> COLLECTION
    UNEXOTICA --> COLLECTION
    LOCAL --> COLLECTION
    COLLECTION --> BROWSER

    APP <-->|control, status| PLAYER
    AUDIO -->|pulls audio| PLAYER
```


