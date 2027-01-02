// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! `UnExoticA`, the archive of Amiga game and demo music. Its games are LHA files, and
//! what is in them is unknown until one is opened.

use crate::index::level;
use crate::lha::{self, Unpacked, unlha};
use crate::modland::tagged;
use crate::namesakes::stem;
use crate::source::Snapshot;
use crate::table::{self, Row, Table, is_plain, name, words};
use crate::{
    Checksum, Companion, Entry, Folder, Host, Loaded, Location, Names, Platform, SourceId, Tune,
    TuneId, Verdict,
};
use std::collections::HashSet;
use std::io;
use std::sync::{Arc, LazyLock};

/// Every archive there was at the last crawl, as the server has no such list.
const INDEX: &str = include_str!("unexotica.txt");
/// The songs in nearly all of them, with checksums. Made by an example of crabsid-core.
const SONGS: &str = include_str!("unexotica_songs.txt");
const COMMENT: char = '#';
/// Before the size of an archive.
const SEPARATOR: char = '\t';

/// The most that an archive may hold, far above what any does.
const LARGEST_ARCHIVE: u64 = 256 * 1024 * 1024;

/// The folder for files that are only perhaps music. No file can be in a real one: `:`
/// ends the name of a volume.
const UNSURE: &str = ":unsure";
const UNSURE_NAME: &str = "Perhaps music";

type Judge = dyn Fn(&str, &[u8]) -> Verdict + Send + Sync;

pub struct Unexotica {
    /// All songs, and as folders the archives of which nobody has listed them.
    table: Arc<Table>,
    judge: Box<Judge>,
}

/// The same for every mirror.
static TABLE: LazyLock<Arc<Table>> = LazyLock::new(|| {
    let mut listed = HashSet::new();
    let mut rows = songs(SONGS, &mut listed);
    let unlisted = archives(INDEX).filter(|path| !listed.contains(path));
    rows.extend(
        unlisted.map(|path| Row::folder(path, table::title(path), composer(path), Platform::Amiga)),
    );
    Arc::new(Table::new(rows))
});

impl Unexotica {
    pub fn new(judge: impl Fn(&str, &[u8]) -> Verdict + Send + Sync + 'static) -> Self {
        Self {
            table: Arc::clone(&TABLE),
            judge: Box::new(judge),
        }
    }

    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            table: Some(Arc::clone(&self.table)),
            is_complete: true,
        }
    }

    /// What is in `folder`, if that is an archive or in one.
    pub async fn open(
        &self,
        host: &impl Host,
        id: &SourceId,
        folder: &str,
    ) -> Option<io::Result<Vec<Entry>>> {
        let (archive, _) = split(folder).filter(|_| is_safe(folder))?;
        let files = unpack(host, id, archive).await;
        Some(files.and_then(|files| self.list(id, folder, archive, &files)))
    }

    fn list(
        &self,
        id: &SourceId,
        folder: &str,
        archive: &str,
        files: &[lha::File],
    ) -> io::Result<Vec<Entry>> {
        let (mut sure, mut unsure) = (vec![], vec![]);
        for (path, bytes) in files {
            match (self.judge)(name(path), bytes) {
                Verdict::Music => sure.push(format!("{archive}/{path}")),
                Verdict::Perhaps => unsure.push(format!("{archive}/{path}")),
                Verdict::No => (),
            }
        }
        if sure.is_empty() && unsure.is_empty() {
            return Err(io::Error::other("nothing here can be played"));
        }
        let unsure_folder = format!("{archive}/{UNSURE}");
        if folder == unsure_folder {
            // From any folder, side by side.
            return Ok(unsure.iter().map(|path| tune(id, path)).collect());
        }
        let mut entries = skip_lone_folders(id, folder, &sure);
        if folder == archive && !unsure.is_empty() {
            // Last, as few of these are music.
            entries.push(Entry::Folder {
                path: unsure_folder,
                name: UNSURE_NAME.into(),
            });
        }
        Ok(entries)
    }

    /// The tune at `path` with every file below its folder, as only its player knows
    /// which of them it needs.
    pub async fn load(&self, host: &impl Host, id: &SourceId, path: &str) -> io::Result<Loaded> {
        let (archive, inside) = split(path).ok_or(io::ErrorKind::NotFound)?;
        let mut files = unpack(host, id, archive).await?;
        let at = files.iter().position(|(path, _)| path == inside);
        let (_, bytes) = files.remove(at.ok_or(io::ErrorKind::NotFound)?);
        let folder = table::folder(inside);
        let companions = files.into_iter().filter_map(|(path, bytes)| {
            let name = path.strip_prefix(folder)?.to_string();
            Some(Companion { name, bytes })
        });
        Ok(Loaded {
            origin: id.origin(path),
            name: name(inside).to_string(),
            checksum: Checksum::of(&bytes),
            bytes,
            companions: companions.collect(),
        })
    }
}

/// Whether `path` can be that of a file in an archive, and leads nowhere else.
pub fn is_tune(path: &str) -> bool {
    is_safe(path) && split(path).is_some_and(|(_, inside)| !inside.is_empty())
}

/// Whether `path` stays below the root, also with a mirror on Windows. Folders in
/// archives never end with a backslash here.
fn is_safe(path: &str) -> bool {
    is_plain(path) && !path.contains('\\')
}

/// What is in an `archive`. A copy that may lack files only does while there is no other.
async fn unpack(host: &impl Host, id: &SourceId, archive: &str) -> io::Result<Vec<lha::File>> {
    let kept = host.kept(&id.address(archive)).await;
    let cut = match kept.and_then(|bytes| files(archive, &bytes).ok()) {
        Some((files, true)) => return Ok(files),
        kept => kept,
    };
    match (download(host, id, archive).await, cut) {
        (Err(_), Some((files, _))) => Ok(files),
        (downloaded, _) => downloaded,
    }
}

/// Keeps an `archive` only once all of it was unpacked, and is there: servers may answer
/// with something else, such as a login page.
async fn download(host: &impl Host, id: &SourceId, archive: &str) -> io::Result<Vec<lha::File>> {
    let bytes = host.download(&id.request(archive)).await?;
    let (files, is_complete) = files(archive, &bytes)?;
    if is_complete {
        // Only a loss of speed. As it came, since it has checksums of its own.
        let _ = host.keep(&id.address(archive), &bytes).await;
    }
    Ok(files)
}

/// What is in `bytes`, and whether that is all of the `archive`. Some have no end, by
/// which one cut between two files shows, but the index knows how long they are.
fn files(archive: &str, bytes: &[u8]) -> io::Result<(Vec<lha::File>, bool)> {
    let Unpacked { mut files, has_end } = unlha(bytes, LARGEST_ARCHIVE)?;
    // Of files with the same name, only the first can be told by its path.
    let mut seen = HashSet::new();
    files.retain(|(path, _)| !path.is_empty() && seen.insert(path.clone()));
    Ok((files, has_end || size(archive) == Some(bytes.len())))
}

/// What is in `folder`, or in the first one below it with more than a folder: nearly
/// every archive has all its files in one.
fn skip_lone_folders(id: &SourceId, folder: &str, tunes: &[String]) -> Vec<Entry> {
    let top = format!("{folder}/");
    let folders = tunes.iter().filter(|path| path.starts_with(&top));
    let folders = folders.map(|path| table::folder(path));
    // At once, as an archive may have any number of folders in each other.
    let shared = folders.reduce(shared_folder).unwrap_or(&top);
    below(id, shared.trim_end_matches('/'), tunes)
}

/// The closest folder that both are in; all of them end with a `/`.
fn shared_folder<'a>(one: &'a str, other: &str) -> &'a str {
    let letters = one.bytes().zip(other.bytes());
    let same = letters.take_while(|(a, b)| a == b).count();
    let end = one.as_bytes()[..same].iter().rposition(|it| *it == b'/');
    &one[..end.map_or(0, |at| at + 1)]
}

fn below(id: &SourceId, folder: &str, tunes: &[String]) -> Vec<Entry> {
    let inside = |path| Some((str::strip_prefix(path, folder)?.strip_prefix('/')?, path));
    let subfolder = |name: &str| Entry::Folder {
        path: format!("{folder}/{name}"),
        // Whoever packed these chose their names.
        name: name.to_string(),
    };
    let tunes = tunes.iter().map(String::as_str);
    level(tunes.filter_map(inside), subfolder, |_, path| {
        tune(id, path)
    })
}

fn tune(id: &SourceId, path: &str) -> Entry {
    Entry::Tune {
        path: path.to_string(),
        name: name(path).to_string(),
        tune: Box::new(describe(id, path)),
    }
}

/// What the `path` of a tune tells about it, whether its archive has been opened or not.
pub fn describe(id: &SourceId, path: &str) -> Tune {
    let row = song(path);
    let location = Location {
        source: id.clone(),
        path: path.to_string(),
        origin: id.origin(path),
    };
    Tune {
        id: TuneId::at(id, path),
        title: row.title.unwrap_or_default(),
        author: row.author,
        album: row.album,
        about: None,
        format: row.format,
        platform: row.platform,
        lengths: vec![],
        checksum: None,
        locations: vec![location],
    }
}

/// What people call a folder, or an archive, with this `name`.
pub fn folder_name(name: &str) -> String {
    match is_archive(name) {
        true => table::title(name),
        false => words(name),
    }
}

/// What the `path` of an archive tells about it.
pub fn folder(source: &SourceId, path: &str) -> Option<Folder> {
    is_archive(path).then(|| Folder {
        source: source.clone(),
        path: path.to_string(),
        name: table::title(path),
        author: composer(path),
    })
}

/// The songs in a `list` with lines such as `archive`, and below it `<TAB>MD5<TAB>path`.
/// Adds each archive to those `listed`.
fn songs<'a>(list: &'a str, listed: &mut HashSet<&'a str>) -> Vec<Row> {
    let mut archive = "";
    let mut rows = vec![];
    for line in list.lines().filter(|line| !line.starts_with(COMMENT)) {
        let Some((checksum, path)) = line
            .strip_prefix(SEPARATOR)
            .and_then(|it| it.split_once(SEPARATOR))
        else {
            archive = line;
            listed.insert(archive);
            continue;
        };
        let mut row = song(&format!("{archive}/{path}"));
        row.checksum = checksum.parse().ok();
        rows.push(row);
    }
    rows
}

/// What the `path` of a song tells.
fn song(path: &str) -> Row {
    let Some((archive, _)) = split(path) else {
        return Row::folder(path, name(path).into(), None, Platform::Amiga);
    };
    let (title, format) = tagged(name(path)).unwrap_or((name(path), None));
    let names = Names {
        title: words(title),
        author: composer(archive),
        album: Some(table::title(archive)),
        format: "",
        platform: Platform::Amiga,
    };
    Row::packed(path, names, format)
}

fn archives(index: &str) -> impl Iterator<Item = &str> {
    let lines = index.lines();
    lines
        .filter(|line| !line.is_empty() && !line.starts_with(COMMENT))
        .map(|line| line.split_once(SEPARATOR).map_or(line, |(path, _)| path))
        .filter(|path| !is_cd_audio(path))
}

/// How many bytes an `archive` had at the last crawl.
fn size(archive: &str) -> Option<usize> {
    let mut lines = INDEX.lines();
    let size = lines.find_map(|line| line.strip_prefix(archive)?.strip_prefix(SEPARATOR));
    size?.parse().ok()
}

/// Tracks from a game's CD, which are nothing for an Amiga's players.
fn is_cd_audio(archive: &str) -> bool {
    stem(archive).ends_with("_cdda")
}

/// The folder that an `archive` is in.
fn composer(archive: &str) -> Option<String> {
    let (folder, _) = archive.rsplit_once('/')?;
    Some(words(name(folder)))
}

/// The archive that `path` leads to or into, and the rest of the path.
fn split(path: &str) -> Option<(&str, &str)> {
    let ends = path.match_indices('/').map(|(at, _)| at);
    ends.chain([path.len()])
        .find(|&end| is_archive(&path[..end]))
        .map(|end| (&path[..end], path[end..].trim_start_matches('/')))
}

fn is_archive(path: &str) -> bool {
    let path = path.to_ascii_lowercase();
    path.ends_with(".lha") || path.ends_with(".lzh")
}
