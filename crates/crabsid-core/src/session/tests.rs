// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

use super::testing::{BREAKS_OFF, ENDS, FALLBACK, STEADY, only, play_buffer, session};
use super::*;
use crate::arrangement::Column;
use crate::collection::testing::{Gate, Shelf, TempFolder, wait_until};
use crate::engine::Progress;
use crate::engine::testing::{FakeEngine, SAMPLE_RATE};
use retro_catalog::Source;
use std::sync::Mutex;

/// A playlist of tunes on a [`shelf`].
pub fn list(names: &[&str]) -> Playlist {
    let mut playlist = Playlist::default();
    for name in names {
        playlist.add(&on_shelf(name), None);
    }
    playlist
}

fn on_shelf(name: &str) -> String {
    format!("Shelf://{name}")
}

/// A session playing the first of `tunes`, which are all in its playlist and in
/// a collection. Those called "stuck" wait for `gate`.
fn playing(gate: &Gate, tunes: &[&'static str]) -> Session {
    let shelf = Shelf::gated("Shelf", tunes, gate);
    let mut session = session(list(tunes), vec![shelf], sequencer::Start::Playlist(None));
    settle(&mut session);
    session
}

/// Updates until nothing is on its way.
pub fn settle(session: &mut Session) {
    wait_until(|| {
        session.update();
        !session.browser.is_busy() || session.is_reading
    });
}

/// Ends the tune, whether it would or not, and lets the next one start.
pub fn play_on(session: &mut Session) {
    session.skip_ahead(FALLBACK);
    settle(session);
}

pub fn playing_name(session: &Session) -> &str {
    let source = session.source().unwrap_or_default();
    source.strip_prefix("Shelf://").unwrap_or(source)
}

/// Searches, and waits for the results.
pub fn search(session: &mut Session, query: &str) {
    session.search(query);
    settle(session);
}

/// The titles on screen.
pub fn names(session: &Session) -> Vec<String> {
    let rows = session.rows(0..usize::MAX).into_iter();
    rows.map(|row| row.title).collect()
}

fn source_names(session: &Session) -> Vec<String> {
    let sources = session.sources().into_iter();
    sources.map(|it| it.name).collect()
}

/// Takes the notice there must be, and reads it.
fn read_notice(session: &mut Session) -> String {
    let notice = session.take_notice().expect("a notice");
    session.dismiss_notice();
    notice
}

// Invariant: a session can be kept on any thread, for when its window is hidden.
const _: fn() = || {
    fn is_send<T: Send>() {}
    is_send::<Session>();
};

#[test]
fn update_tells_where_the_playlist_is() {
    let mut session = playing(&Gate::default(), &["0 a", "0 b"]);
    assert_eq!(session.queue_row(), Some(0));
    session.skip_ahead(FALLBACK);
    session.update();
    assert_eq!(session.selected_entry(), Some(1));
    settle(&mut session);
    assert_eq!(session.queue_row(), Some(1));
    // A folder has no entries.
    session.open_selected();
    settle(&mut session);
    assert_eq!(session.queue_row(), None);
}

#[test]
fn queue_waits_until_the_notice_is_read() {
    let mut session = playing(&Gate::default(), &["1 a", "broken", "0 c"]);
    play_buffer(&session);
    settle(&mut session);
    // Neither before nor while it is read.
    for _ in 0..3 {
        session.update();
        assert_eq!(session.loading(), None);
    }
    assert_eq!(session.take_notice().as_deref(), Some("Skipped: broken"));
    assert!(session.is_paused());
    session.toggle_pause();
    for _ in 0..3 {
        assert_eq!(session.update().again_in, None);
        assert_eq!(session.loading(), None);
    }
    session.dismiss_notice();
    settle(&mut session);
    assert_eq!(playing_name(&session), "0 c");
}

// Invariant: nothing but the frontend can end this wait, so it has to look.
#[test]
fn notice_may_be_all_that_is_left() {
    let shelves = vec![Shelf::plain("Shelf", &["0 b"])];
    let mut session = session(
        list(&["broken", "0 b"]),
        shelves,
        sequencer::Start::Playlist(None),
    );
    settle(&mut session);
    assert_eq!(session.update().again_in, None);
    assert!(!session.is_finished());
    assert_eq!(read_notice(&mut session), "Skipped: broken");
    session.toggle_pause();
    settle(&mut session);
    assert_eq!(playing_name(&session), "0 b");
}

#[test]
fn notices_come_one_at_a_time() {
    let mut session = playing(&Gate::default(), &["2 a"]);
    session.search("x");
    session.select(0);
    session.close_search();
    play_buffer(&session);
    session.update();
    session.report("another".into(), false);
    assert_eq!(read_notice(&mut session), "Playback error: crashed");
    assert_eq!(read_notice(&mut session), "another");
    assert_eq!(session.take_notice(), None);
}

#[test]
fn subsong_that_does_not_start_is_told_and_passed() {
    let mut session = playing(&Gate::default(), &["5 a", "0 b"]);
    assert_eq!(session.info().title, BREAKS_OFF.to_string());
    play_buffer(&session);
    settle(&mut session);
    assert_eq!(read_notice(&mut session), "Init error: bad subsong");
    session.toggle_pause();
    play_on(&mut session);
    assert_eq!(playing_name(&session), "0 b");
    assert_eq!(session.info().title, STEADY.to_string());
}

#[test]
fn queue_ends_until_the_user_asks() {
    let mut session = playing(&Gate::default(), &["1 a", "broken"]);
    assert!(!session.is_finished());
    play_buffer(&session);
    settle(&mut session);
    read_notice(&mut session);
    session.toggle_pause();
    assert_eq!(session.update().again_in, None);
    assert!(session.is_finished());
    session.play_entry(0);
    settle(&mut session);
    assert!(!session.is_finished());
}

/// Whether a tune ends the session, once its time is up, too.
macro_rules! only_tune_tests {
    ($($name:ident: $kind:expr => $finished:expr;)*) => {$(
        #[test]
        fn $name() {
            let mut session = only($kind);
            session.skip_ahead(FALLBACK);
            play_buffer(&session);
            session.update();
            assert_eq!(session.is_finished(), $finished);
        }
    )*};
}

only_tune_tests! {
    only_tune_ends_the_session: ENDS => true;
    only_tune_plays_for_as_long_as_it_likes: STEADY => false;
}

/// What a session waits for, and how soon it looks again.
macro_rules! again_tests {
    ($($name:ident: $tunes:expr, $act:expr => $again:expr;)*) => {$(
        #[test]
        fn $name() {
            let gate = Gate::default();
            let mut session = playing(&gate, &$tunes);
            let act: fn(&mut Session) = $act;
            act(&mut session);
            assert_eq!(session.update().again_in, $again);
        }
    )*};
}

again_tests! {
    looks_again_while_playing: ["0 a"], |_| {} => Some(WHILE_PLAYING);
    looks_again_while_loading: ["0 a", "0 stuck"], |it| it.play_entry(1) => Some(WHILE_LOADING);
    looks_again_while_loading_in_a_pause: ["0 a", "0 stuck"], |it| {
        it.play_entry(1);
        it.toggle_pause();
    } => Some(WHILE_LOADING);
    rests_in_a_pause: ["0 a"], Session::toggle_pause => None;
    rests_after_a_cancelled_next_tune: ["1 a", "0 stuck"], |it| {
        play_buffer(it);
        it.update();
        assert!(it.cancel());
    } => None;
    rests_without_music: [], |_| {} => None;
    // Not at once, over and over.
    waits_for_an_unread_notice: ["0 a"], |it| {
        search(it, "x");
        it.report("unread".into(), false);
        it.skip_ahead(FALLBACK);
    } => Some(WHILE_PLAYING);
}

#[test]
fn looks_again_when_the_time_is_up() {
    const LEFT: Duration = Duration::from_millis(20);
    let mut session = playing(&Gate::default(), &["0 a"]);
    session.skip_ahead(Shelf::LENGTH - LEFT);
    let again_in = session.update().again_in;
    assert!(again_in.is_some_and(|wait| wait <= LEFT), "{again_in:?}");
}

/// The tunes that play when the frontend updates only `after` a tune ended and
/// whatever it needs has arrived.
fn heard(after: fn(&mut Session)) -> Vec<String> {
    let tunes = ["1 a", "4 b", "1 c", "1 d"];
    let mut session = playing(&Gate::default(), &tunes);
    let mut heard = vec![];
    for _ in 0..6 {
        let song = session.info().subsong;
        heard.push(format!("{}@{song}", playing_name(&session)));
        play_buffer(&session);
        after(&mut session);
    }
    heard
}

// Invariant: a frontend that is seldom updated plays the same, if later.
#[test]
fn rare_updates_change_nothing() {
    let often = heard(settle);
    let rarely = heard(|session| {
        // One for the end, and one for the tune that arrived meanwhile.
        session.update();
        std::thread::sleep(Duration::from_millis(20));
        session.update();
    });
    assert_eq!(
        often,
        ["1 a@1", "4 b@1", "4 b@2", "1 c@1", "1 d@1", "1 d@1"]
    );
    assert_eq!(rarely, often);
}

// A frontend may be hidden while several things arrive.
#[test]
fn one_update_takes_in_all_that_arrived() {
    let gate = Gate::default();
    let mut session = playing(&gate, &["0 a", "0 stuck", "stuck/0 b"]);
    let row = names(&session).iter().position(|name| name == "stuck");
    session.select(row.unwrap());
    session.open_selected();
    session.play_entry(1);
    gate.wait_for_guests(2);
    gate.open();
    std::thread::sleep(Duration::from_millis(50));
    session.update();
    assert_eq!(playing_name(&session), "0 stuck");
    assert_eq!(session.view().title, "Shelf › stuck");
}

#[test]
fn cancel_says_whether_anything_was_loading() {
    let mut session = playing(&Gate::default(), &["0 a", "0 stuck"]);
    assert!(!session.cancel());
    session.play_entry(1);
    assert_eq!(session.loading(), Some("0 stuck"));
    assert!(session.cancel());
    assert_eq!(session.loading(), None);
    assert_eq!(playing_name(&session), "0 a");
}

/// A session whose tune plays on after its time, as the user gave up the next.
fn past_its_time() -> Session {
    let mut session = playing(&Gate::default(), &["1 a", "0 stuck"]);
    session.skip_ahead(FALLBACK);
    session.update();
    assert!(session.cancel());
    session
}

#[test]
fn tune_past_its_time_is_still_watched() {
    let mut session = past_its_time();
    assert_eq!(session.update().again_in, Some(WHILE_PLAYING));
    assert!(!session.is_finished());
}

#[test]
fn new_playlist_follows_a_tune_past_its_time() {
    let mut session = past_its_time();
    open_list(&mut session, &["0 y"]);
    session.skip_ahead(FALLBACK);
    session.update();
    assert_eq!(session.loading(), Some("0 y"));
}

#[test]
fn new_playlist_after_the_end_waits_for_the_user() {
    let mut session = playing(&Gate::default(), &["1 a"]);
    session.remove_entry(0);
    play_buffer(&session);
    session.update();
    assert!(session.is_finished());
    open_list(&mut session, &["0 x"]);
    session.skip_ahead(FALLBACK);
    assert_eq!(session.update().again_in, None);
    assert!(session.is_finished());
}

#[test]
fn new_playlist_follows_a_tune_paused_past_its_time() {
    let mut session = past_its_time();
    session.toggle_pause();
    assert!(!session.is_finished());
    open_list(&mut session, &["0 y"]);
    session.toggle_pause();
    session.skip_ahead(FALLBACK);
    session.update();
    assert_eq!(session.loading(), Some("0 y"));
}

#[test]
fn nothing_is_finished_while_a_choice_loads() {
    let mut session = playing(&Gate::default(), &["1 a", "0 stuck"]);
    session.remove_entry(1);
    play_buffer(&session);
    session.update();
    assert!(!session.is_finished(), "the last entry repeats");
    assert!(session.cancel());
    assert!(session.is_finished());
    session.add(&on_shelf("0 stuck"), None);
    session.play_entry(1);
    assert!(!session.is_finished());
}

// The sound card does not wait for an update to be over.
#[test]
fn end_during_an_update_is_not_slept_through() {
    let mut session = past_its_time();
    session.update();
    play_buffer(&session);
    assert!(session.again_in().is_some());
}

/// The row that plays, after some have been removed from "0 a" to "0 d" while the
/// second plays.
macro_rules! queue_row_tests {
    ($($name:ident: $removed:expr => $row:expr;)*) => {$(
        #[test]
        fn $name() {
            let mut session = playing(&Gate::default(), &["0 a", "0 b", "0 c", "0 d"]);
            session.play_entry(1);
            settle(&mut session);
            session.remove_entry($removed);
            assert_eq!(session.queue_row(), $row);
        }
    )*};
}

queue_row_tests! {
    row_moves_up_with_the_tune: 0 => Some(0);
    removed_tune_has_no_row: 1 => None;
    row_stays_above_a_removed_entry: 2 => Some(1);
}

#[test]
fn given_up_choice_has_no_row() {
    let mut session = playing(&Gate::default(), &["0 a", "0 stuck"]);
    session.play_entry(1);
    session.cancel();
    assert_eq!(session.queue_row(), Some(0));
}

// Saved playlists are read from elsewhere.
#[test]
fn added_file_is_found_from_anywhere() {
    let mut session = session(Playlist::default(), vec![], sequencer::Start::Idle);
    assert!(!session.is_modified());
    assert!(session.add("Cargo.toml", None));
    assert!(session.is_modified());
    let source = &session.playlist().entries[0].source;
    assert!(Path::new(source).is_absolute(), "{source}");
    let source = source.clone();
    assert!(!session.add(&source, None));
    let url = "https://example.invalid/a.sid";
    assert!(session.add(url, None));
    assert_eq!(session.playlist().entries[1].source, url);
}

/// Writes a playlist of `names`, and opens it.
fn open_list(session: &mut Session, names: &[&str]) {
    let folder = TempFolder::new();
    let path = folder.path().join("new.m3u");
    list(names).save(&path).unwrap();
    session.open_playlist(&path).unwrap();
}

/// After "0 a", with a new playlist of "0 y" and "0 x".
macro_rules! new_playlist_tests {
    ($($name:ident: $act:expr => $now:expr, $then:expr;)*) => {$(
        #[test]
        fn $name() {
            let gate = Gate::default();
            let mut session = playing(&gate, &["0 a", "0 stuck", "0 x", "0 y"]);
            let act: fn(&mut Session) = $act;
            act(&mut session);
            open_list(&mut session, &["0 y", "0 x"]);
            assert_eq!(session.sequencer.is_waiting(), session.browser.has_tune());
            gate.open();
            settle(&mut session);
            assert_eq!(playing_name(&session), $now);
            play_on(&mut session);
            assert_eq!(playing_name(&session), $then);
        }
    )*};
}

new_playlist_tests! {
    new_playlist_follows_the_current_tune: |_| {} => "0 a", "0 y";
    new_playlist_replaces_the_next_tune: |it| {
        it.skip_ahead(FALLBACK);
        it.update();
        assert_eq!(it.loading(), Some("0 stuck"));
    } => "0 y", "0 x";
    new_playlist_replaces_a_chosen_entry: |it| it.play_entry(1) => "0 a", "0 y";
    // The user asked for it apart from any playlist.
    new_playlist_leaves_a_choice_from_a_folder: |it| {
        it.open_selected();
        settle(it);
        it.select(1);
        it.open_selected();
        assert_eq!(it.loading(), Some("0 stuck*"));
    } => "0 stuck", "0 x";
}

#[test]
fn opening_a_playlist_starts_nothing() {
    let shelves = vec![Shelf::plain("Shelf", &["0 x"])];
    let mut session = session(Playlist::default(), shelves, sequencer::Start::Idle);
    open_list(&mut session, &["0 x"]);
    play_on(&mut session);
    assert_eq!(session.source(), None);
    session.play_entry(0);
    settle(&mut session);
    assert_eq!(playing_name(&session), "0 x");
}

#[test]
fn unreadable_playlist_leaves_the_old_one() {
    let mut session = playing(&Gate::default(), &["0 a", "0 b"]);
    session.remove_entry(1);
    let missing = TempFolder::new().path().join("missing.m3u");
    assert!(session.open_playlist(&missing).is_err());
    assert_eq!(session.playlist().len(), 1);
    assert!(session.is_modified());
}

#[test]
fn changes_count_until_they_are_saved() {
    let folder = TempFolder::new();
    let path = folder.path().join("list.m3u");
    Playlist::default().save(&path).unwrap();
    let mut session = playing(&Gate::default(), &["0 a"]);
    session.open_playlist(&path).unwrap();
    assert!(!session.is_modified());
    for _ in 0..2 {
        // Also if the last change was none.
        session.add_current();
        assert!(session.is_modified());
    }
    assert!(!session.add(&on_shelf("0 a"), Some(1)));
    session.save_playlist().unwrap();
    assert!(!session.is_modified());
    assert_eq!(Playlist::load(&path).unwrap().entries.len(), 1);
    session.remove_entry(5);
    assert!(!session.is_modified());
    session.remove_entry(0);
    assert!(session.is_modified());
    session.playlist_path = folder.path().join("missing").join("list.m3u");
    assert!(session.save_playlist().is_err());
    assert!(session.is_modified());
}

#[test]
fn commands_reach_what_they_are_for() {
    let mut session = playing(&Gate::default(), &["4/a", "0 b"]);
    let title = |session: &Session| session.view().title;
    assert!(!session.is_paused());

    session.play_song(2);
    assert_eq!(session.info().subsong, 2);
    session.open_selected();
    settle(&mut session);
    search(&mut session, "0");
    assert_eq!(title(&session), "Search: 0 (1 found)");
    session.close_search();
    assert_eq!(title(&session), "Shelf › 4");
    session.close_search();
    assert_eq!(title(&session), "Shelf › 4");
    session.go_back();
    assert_eq!(title(&session), "Shelf");
    assert!(!session.browser.is_busy());
    session.refresh();
    assert!(session.browser.is_busy());
}

// Nobody would ever end it otherwise.
#[test]
fn session_without_a_tune_is_finished() {
    let folder = TempFolder::new();
    folder.write("list.m3u", "#EXTM3U");
    let start = Start::Only { song: None };
    let mut session = Session::open(settings(&folder), start).unwrap();
    assert_eq!(session.update().again_in, None);
    assert!(session.is_finished());
}

#[test]
fn only_sessions_that_play_on_load_indexes() {
    let folder = TempFolder::new();
    folder.write("list.m3u", "");
    for (start, loads) in [
        (Start::First { song: None }, true),
        (Start::Only { song: None }, false),
    ] {
        let home = Some(folder.path().to_path_buf());
        let settings = Settings {
            archives: vec![gone("Archive")],
            home,
            ..settings(&folder)
        };
        let session = Session::open(settings, start).unwrap();
        assert_eq!(session.browser.is_busy(), loads);
    }
}

/// Settings that keep away from the user's own files, and from the network.
fn settings(folder: &TempFolder) -> Settings {
    Settings {
        playlist: folder.path().join("list.m3u"),
        caches: None,
        home: None,
        ..Settings::new(platform::Settings::default(), SAMPLE_RATE)
    }
}

/// An archive that is not there.
fn gone(name: &str) -> Archive {
    Archive::new(name, "file:///nowhere", Source::hvsc)
}

// Invariant: what there is to browse is for the frontend to say, on any platform.
#[test]
fn only_given_archives_are_there() {
    let folder = TempFolder::new();
    let open = |archives, home| {
        let settings = Settings {
            archives,
            home,
            ..settings(&folder)
        };
        Session::open(settings, Start::Idle).unwrap()
    };
    let home = Some(folder.path().to_path_buf());
    assert!(source_names(&open(vec![], None)).is_empty());
    let one = source_names(&open(vec![gone("One")], home));
    assert_eq!(one, ["One", "Local files"]);
}

#[test]
fn new_playlists_have_the_starter_tunes() {
    let folder = TempFolder::new();
    let settings = || Settings {
        starter_tunes: vec!["http://127.0.0.1:9/a.sid@2".into()],
        ..settings(&folder)
    };
    let sources = |session: Session| {
        let entries = session.playlist().entries.iter();
        let entries = entries.map(|entry| (entry.source.clone(), entry.subsong));
        entries.collect::<Vec<_>>()
    };
    let new = Session::open(settings(), Start::Idle).unwrap();
    assert_eq!(sources(new), [("http://127.0.0.1:9/a.sid".into(), Some(2))]);
    folder.write("list.m3u", "#EXTM3U");
    let existing = Session::open(settings(), Start::Idle).unwrap();
    assert_eq!(sources(existing), []);
}

// A frontend may open its session on another thread.
#[test]
fn settings_can_change_threads() {
    fn check<T: Send>() {}
    check::<Settings>();
}

#[cfg(feature = "c64")]
#[test]
fn named_folders_are_collections_of_their_own() {
    let folder = TempFolder::new();
    let settings = Settings {
        music: vec![
            "/a/Music".into(),
            "/b/Music".into(),
            "/b/Archive".into(),
            "/c/Local files".into(),
        ],
        archives: vec![gone("Archive")],
        home: Some(folder.path().into()),
        ..settings(&folder)
    };
    let names = source_names(&Session::open(settings, Start::Idle).unwrap());
    let expected = [
        "Archive",
        "Music",
        "Music 2",
        "Archive 2",
        "Local files 2",
        "Local files",
    ];
    assert_eq!(names, expected);
}

// Invariant: no tune is offered that cannot play. The folder may be remembered from
// another build.
#[cfg(not(feature = "c64"))]
#[test]
fn folders_of_sids_need_a_player_for_them() {
    let folder = TempFolder::new();
    folder.write("Music/a.sid", "PSID");
    let settings = Settings {
        music: vec![folder.path().join("Music")],
        ..settings(&folder)
    };
    let session = Session::open(settings, Start::Idle).unwrap();
    let names = names(&session);
    assert!(names.iter().all(|name| name != "Music"), "{names:?}");
}

#[test]
fn unreadable_files_are_errors_at_the_start() {
    let folder = TempFolder::new();
    folder.write("list.m3u", "");
    folder.write("tune", "no music");
    let song = None;
    let settings = || settings(&folder);
    let outcome = |settings, start| Session::open(settings, start).err();

    let missing = Settings {
        files: vec!["missing".into()],
        ..settings()
    };
    let why = outcome(missing, Start::First { song });
    assert!(matches!(why, Some(OpenError::Load(_))));

    let unknown = || Settings {
        files: vec![folder.path().join("tune")],
        ..settings()
    };
    for start in [Start::First { song }, Start::Only { song }] {
        let why = outcome(unknown(), start);
        assert!(matches!(
            why,
            Some(OpenError::Tune(EngineError::UnknownFormat))
        ));
    }

    let not_a_file = Settings {
        playlist: folder.path().into(),
        ..settings()
    };
    let why = outcome(not_a_file, Start::Playlist { song });
    assert!(matches!(why, Some(OpenError::Playlist(_))));
}

#[test]
fn idle_start_leaves_the_playlist_alone() {
    let folder = TempFolder::new();
    folder.write("list.m3u", "missing");
    let mut session = Session::open(settings(&folder), Start::Idle).unwrap();
    settle(&mut session);
    session.skip_ahead(FALLBACK);
    assert_eq!(session.update().again_in, None);
    assert_eq!(session.take_notice(), None);
    assert_eq!(session.playlist().len(), 1);
}

#[test]
fn files_join_the_playlist() {
    let folder = TempFolder::new();
    folder.write("list.m3u", "");
    folder.write("tune", "no music");
    let files = vec![folder.path().join("tune"); 2];
    let settings = Settings {
        files,
        ..settings(&folder)
    };
    let session = Session::open(settings, Start::Playlist { song: None }).unwrap();
    assert_eq!(session.playlist().len(), 1);
    assert!(session.is_modified());
}

const SUBSONGS: u16 = 3;

/// Tells which subsong was asked for, and lacks those after the third.
fn start(song: Option<u16>, files: &[PathBuf], playlist: &Playlist) -> (String, Vec<u16>) {
    let asked = Arc::new(Mutex::new(vec![]));
    let log = Arc::clone(&asked);
    let mut player = Player::new(Box::new(move |_, subsong| {
        let subsong = subsong.unwrap_or(1);
        log.lock().unwrap().push(subsong);
        if subsong > SUBSONGS {
            let subsongs = SUBSONGS;
            return Err(EngineError::NoSuchSubsong { subsong, subsongs });
        }
        Ok(Box::new(FakeEngine("tune", || Ok(Progress::Playing))))
    }));
    let outcome = start_first(&mut player, files, song, playlist, &[]);
    let why = outcome.err().map(|why| why.to_string()).unwrap_or_default();
    let asked = asked.lock().unwrap().clone();
    (why, asked)
}

// Invariant: the user gets the song asked for, or is told why not. A saved
// one is only a hint.
macro_rules! song_tests {
    ($($name:ident: $song:expr, saved $saved:expr => $why:expr, $asked:expr;)*) => {$(
        #[test]
        fn $name() {
            let folder = TempFolder::new();
            folder.write("tune", "tune");
            let file = folder.path().join("tune");
            let mut playlist = Playlist::default();
            playlist.add(file.to_str().unwrap(), $saved);
            let expected = ($why.to_string(), $asked.to_vec());
            assert_eq!(start($song, &[], &playlist), expected);
            if $saved.is_none() {
                let files = [file];
                assert_eq!(start($song, &files, &Playlist::default()), expected);
            }
        }
    )*};
}

song_tests! {
    song_asked_for: Some(2), saved None::<u16> => "", [2];
    missing_song_asked_for:
        Some(4), saved None::<u16> => "no subsong 4; the tune has 3", [4];
    saved_song: None, saved Some(2) => "", [2];
    missing_saved_song: None, saved Some(4) => "", [4, 1];
    song_asked_for_beats_a_saved_one: Some(3), saved Some(2) => "", [3];
}

#[test]
fn file_is_found_in_the_playlist() {
    let folder = TempFolder::new();
    folder.write("tune", "tune");
    let file = folder.path().join("tune");
    let mut playlist = Playlist::default();
    playlist.add("other", None);
    playlist.add(&source_of(&file), Some(2));
    playlist.add(&source_of(&file), None);
    assert_eq!(row_of(&file, &playlist), Some(2));
}

#[test]
fn playlist_goes_on_from_what_started() {
    let folder = TempFolder::new();
    folder.write("tune", "0");
    let file = folder.path().join("tune");
    let mut player = Player::new(Box::new(|_, _| {
        Ok(Box::new(FakeEngine("tune", || Ok(Progress::Playing))))
    }));
    let mut start =
        |files: &[PathBuf], list: &Playlist| start_first(&mut player, files, None, list, &[]);
    let mut playlist = Playlist::default();
    assert_eq!(start(&[], &playlist).unwrap(), None);
    playlist.add(&source_of(&file), Some(1));
    playlist.add(&source_of(&file), None);
    assert_eq!(start(&[], &playlist).unwrap(), Some(0));
    assert_eq!(start(&[file], &playlist).unwrap(), Some(1));
}

/// Repeatable, and good enough to mix up operations.
struct Dice(u64);

impl Dice {
    const fn roll(&mut self, sides: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % sides
    }
}

fn any_order(dice: &mut Dice) -> Option<Order> {
    let is_reversed = dice.roll(2) == 0;
    let by = match dice.roll(3) {
        0 => Column::Title,
        1 => Column::Length,
        _ => return None,
    };
    Some(Order { by, is_reversed })
}

fn do_anything(session: &mut Session, dice: &mut Dice, list: &Path) {
    let row = usize::try_from(dice.roll(5)).unwrap();
    match dice.roll(19) {
        0 => session.play_entry(row),
        1 => session.remove_entry(row),
        2 => session.select(row),
        3 => session.open_selected(),
        4 => session.go_back(),
        5 => drop(session.cancel()),
        6 => session.toggle_pause(),
        7 => session.play_song(2),
        8 => session.skip_ahead(FALLBACK),
        9 => drop(session.add_current()),
        10 => session.search("0"),
        11 => drop(session.take_notice()),
        12 => session.dismiss_notice(),
        13 => session.open_playlist(list).unwrap(),
        14 => session.sort(any_order(dice)),
        15 => session.sort_playlist(any_order(dice)),
        16 => session.tick(row, dice.roll(3) > 0),
        17 => session.tick_only(row % 2),
        _ => play_buffer(session),
    }
}

/// All that a frontend can see, but for the time.
fn seen(session: &Session) -> String {
    let view = session.view();
    format!(
        "{:?} {:?} {:?} {:?} {:?} {} {:?}",
        session.source(),
        session.info(),
        (view.title, names(session), view.selected),
        (session.playlist_rows(0..9), session.selected_entry()),
        (session.loading(), session.queue_row()),
        session.playlist().len(),
        (
            session.is_paused(),
            session.is_finished(),
            session.notices.len()
        ),
    )
}

/// Invariant: everything on screen is from a ticked source.
fn shows_only_ticked(session: &Session, at: &str) {
    let sources = session.sources();
    for row in session.rows(0..usize::MAX) {
        let is_ticked = |it: &SourceState| it.is_ticked && Some(&it.name) == row.source.as_ref();
        assert!(sources.iter().any(is_ticked), "{at}: {row:?}");
    }
}

// Invariants: a track that the sequencer waits for is on its way, or else the
// music would stop for good; and a session that wants no update needs none.
#[test]
fn no_order_of_events_strands_the_session() {
    const TUNES: [&str; 6] = ["0 a", "1 b", "2 c", "3 d", "4 e", "x/5 f"];
    let folder = TempFolder::new();
    let path = folder.path().join("list.m3u");
    list(&TUNES[1..4]).save(&path).unwrap();
    for seed in 1..=150 {
        let mut dice = Dice(seed);
        let shelves = ["Shelf", "Ape"].map(|name| Shelf::with_index(name, &TUNES));
        let start = sequencer::Start::Playlist(None);
        let mut session = session(list(&TUNES), shelves.into(), start);
        settle(&mut session);
        for step in 0..60 {
            do_anything(&mut session, &mut dice, &path);
            let at = format!("seed {seed}, step {step}");
            assert_eq!(
                session.sequencer.is_waiting(),
                session.browser.has_tune(),
                "{at}"
            );
            let again_in = session.update().again_in;
            assert_eq!(
                session.sequencer.is_waiting(),
                session.browser.has_tune(),
                "{at}"
            );
            if !session.browser.is_busy() {
                shows_only_ticked(&session, &at);
            }
            if again_in.is_none() {
                let before = seen(&session);
                // The sound card goes on meanwhile.
                play_buffer(&session);
                session.update();
                assert_eq!(seen(&session), before, "{at}");
            }
        }
    }
}
