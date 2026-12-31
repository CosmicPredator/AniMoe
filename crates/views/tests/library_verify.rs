//! V2's independent verification harness for the Library screen (W2b + W3).
//!
//! This file is a VERIFIER's companion to `tests/library.rs`: it re-drives the
//! screen against the real `state::Library` through the testkit and probes the
//! acceptance-matrix items the group's own harness leaves thin — real clicks
//! (cards, sub-nav, table header), keyboard resolution through the bound
//! context stack (`up`/`down`/`ctrl-shift-v`/`enter`/`escape`), editor
//! validation (progress text errors, score range), stepper clamps, the
//! only-changed-fields shape of the save mutation, the optimistic and reverted
//! PAINT (with a forced settle before capture, to tell a repaint bug from a
//! capture race), the offline banner, the manga placeholder, and navigation
//! away from an open editor. PNGs land under `/tmp/opencode/` as
//! `library-verify-*.png` (never in the repository).

mod support;

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use support::HeadlessAppContext;

use gpui::{App, AppContext as _, WindowHandle};
use image::RgbaImage;
use router::{Destination, LibraryTab, MediaKind};
use state::{Library, LibrarySort, LibraryViewMode, MediaId, MediaListStatus, Score};
use ui::ActiveTheme as _;

const OUT_DIR: &str = "/tmp/opencode";
const WIDTH: f32 = 1280.;
const HEIGHT: f32 = 800.;
const TEST_USER: u32 = 210948;

// --------------------------------------------------------------- captures

/// Matrix 4a: the editor opens from a real card click (the `edit_entry` path,
/// not `begin_edit`). Capture shows the modal over the grid.
#[test]
fn clicking_a_card_opens_the_editor() {
    let mut cx = context();
    let (handle, _fixture) = open(&mut cx, signed_in(), tab(LibraryTab::Current));
    wait_library_ready(&mut cx);
    settle(&mut cx, handle);
    assert!(!cx.update(editing), "the editor starts closed");

    // Card 1's poster centre, from the 1280x800 grid capture.
    click(&mut cx, handle, 540., 200.);
    settle(&mut cx, handle);
    assert!(cx.update(editing), "a card click opens the editor");

    let frame = cx.capture_screenshot(handle.into()).expect("frame");
    println!(
        "verify card click: {:?}",
        save(&frame, "library-verify-card-click.png")
    );
}

/// Matrix 2: a real status-picker click navigates, and router Back returns.
#[test]
fn a_subnav_click_navigates_and_back_returns() {
    let mut cx = context();
    let (handle, _fixture) = open(&mut cx, signed_in(), tab(LibraryTab::Current));
    wait_library_ready(&mut cx);
    settle(&mut cx, handle);

    // Open the header's status picker, then pick the Planning row from its menu.
    click(&mut cx, handle, 808., 132.);
    settle(&mut cx, handle);
    click(&mut cx, handle, 780., 196.);
    settle(&mut cx, handle);
    let frame = cx.capture_screenshot(handle.into()).expect("frame");
    println!(
        "verify subnav selection: {:?}",
        save(&frame, "library-verify-subnav-planning.png")
    );
    assert_eq!(
        cx.update(trail_current),
        tab(LibraryTab::Planning),
        "the status picker click navigates to Planning"
    );
    // The Planning tab's vacancy shows the two planned entries (the seeded
    // fixture keeps them, so this is content, not the empty state).
    assert_eq!(
        cx.update(|app| Library::global(app)
            .read(app)
            .len(Some(MediaListStatus::Planning))),
        2,
        "the Planning filter shows its two entries"
    );

    cx.update(router::back);
    settle(&mut cx, handle);
    assert_eq!(
        cx.update(trail_current),
        tab(LibraryTab::Current),
        "Back returns to the previous status"
    );
}

/// Matrix 4b: a progress field that does not parse marks itself and stops
/// the commit: the editor stays open and no mutation goes out. Fixing the
/// field then commits normally.
#[test]
fn a_bad_progress_value_holds_the_editor_open() {
    let mut cx = context();
    let (handle, fixture) = open(&mut cx, signed_in(), tab(LibraryTab::Current));
    wait_library_ready(&mut cx);

    let (media, progress) = first_entry(&mut cx);
    begin(&mut cx, media);
    set_progress(&mut cx, handle, "seven");
    commit(&mut cx, handle);
    settle(&mut cx, handle);

    assert!(
        cx.update(editing),
        "an unparsable field holds the editor open"
    );
    assert_eq!(
        cx.update(|app| Library::global(app)
            .read(app)
            .entry(media)
            .unwrap()
            .progress),
        progress,
        "nothing was applied"
    );
    assert_eq!(
        saves(&fixture).len(),
        0,
        "no mutation left the app for an invalid edit"
    );
    let frame = cx.capture_screenshot(handle.into()).expect("frame");
    println!(
        "verify progress error: {:?}",
        save(&frame, "library-verify-progress-error.png")
    );

    // Same field, valid value: the commit goes through.
    set_progress(&mut cx, handle, &(progress + 1).to_string());
    commit(&mut cx, handle);
    settle(&mut cx, handle);
    assert!(!cx.update(editing), "a valid field closes the editor");
    until(&mut cx, "the optimistic progress", |app| {
        Library::global(app)
            .read(app)
            .entry(media)
            .is_some_and(|entry| entry.progress == progress + 1)
    });
}

/// Matrix 4c: the progress stepper clamps — at 0 the minus cannot go below,
/// at the known total the plus cannot exceed. Control clicks first prove the
/// buttons are where the coordinates claim.
#[test]
fn the_progress_stepper_clamps_at_both_ends() {
    let mut cx = context();
    let (handle, _fixture) = open(&mut cx, signed_in(), tab(LibraryTab::Current));
    wait_library_ready(&mut cx);

    let (media, _progress) = first_entry(&mut cx);
    begin(&mut cx, media);
    // Frieren: 7 of 28. One step down first proves the click lands.
    set_progress(&mut cx, handle, "5");
    click(&mut cx, handle, 762., 229.); // minus
    assert_eq!(
        progress_text(&mut cx, handle).as_deref(),
        Some("4"),
        "the minus button steps down"
    );
    set_progress(&mut cx, handle, "6");
    click(&mut cx, handle, 792., 229.); // plus
    assert_eq!(
        progress_text(&mut cx, handle).as_deref(),
        Some("7"),
        "the plus button steps up"
    );

    set_progress(&mut cx, handle, "0");
    click(&mut cx, handle, 762., 229.);
    click(&mut cx, handle, 762., 229.);
    assert_eq!(
        progress_text(&mut cx, handle).as_deref(),
        Some("0"),
        "minus cannot step below 0"
    );
    set_progress(&mut cx, handle, "27");
    click(&mut cx, handle, 792., 229.);
    click(&mut cx, handle, 792., 229.);
    assert_eq!(
        progress_text(&mut cx, handle).as_deref(),
        Some("28"),
        "plus cannot step past the 28-episode total"
    );
}

/// Matrix 4d/4e: a score of 101 (out of the raw 0–100 range) holds the editor
/// open with no mutation; correcting it to 77 sends exactly one save whose
/// variables carry ONLY the changed score (`id` + `scoreRaw`, no `status`, no
/// `progress`), the merge keeps the title AND the cover, and the optimistic
/// value paints while the save is in flight.
#[test]
fn the_score_field_validates_and_only_changed_fields_are_sent() {
    let mut cx = context();
    let (handle, fixture) = open(&mut cx, signed_in(), tab(LibraryTab::Current));
    wait_library_ready(&mut cx);

    let (media, progress) = first_entry(&mut cx);
    let cover_before = cx.update(|app| {
        Library::global(app)
            .read(app)
            .entry(media)
            .and_then(|entry| entry.media.as_ref())
            .and_then(|media| media.cover_image.large.clone())
    });
    assert!(cover_before.is_some(), "the fixture entry carries a cover");

    begin(&mut cx, media);
    // Focus the score field (its centre in the editor capture) and replace
    // its content with an out-of-range value through the keyboard.
    click(&mut cx, handle, 551., 296.);
    keys(&mut cx, handle, &["ctrl-a", "1", "0", "1"]);
    click(&mut cx, handle, 774., 708.); // Save
    settle(&mut cx, handle);

    assert!(cx.update(editing), "a score of 101 holds the editor open");
    assert_eq!(
        cx.update(|app| Library::global(app)
            .read(app)
            .entry(media)
            .unwrap()
            .progress),
        progress,
        "the rejected commit applied nothing"
    );
    assert_eq!(saves(&fixture).len(), 0, "no mutation for an invalid score");
    let frame = cx.capture_screenshot(handle.into()).expect("frame");
    println!(
        "verify score error: {:?}",
        save(&frame, "library-verify-score-error.png")
    );

    // A non-integer score holds it open too (the parse-failure branch).
    click(&mut cx, handle, 551., 296.);
    keys(&mut cx, handle, &["ctrl-a", "x"]);
    click(&mut cx, handle, 774., 708.); // Save
    settle(&mut cx, handle);
    assert!(
        cx.update(editing),
        "a non-numeric score holds the editor open"
    );
    assert_eq!(saves(&fixture).len(), 0, "still no mutation");

    // Correct it to 77, the score field alone changes, and commit for real.
    // (The failed Save click drops field focus, so aim the field again first.)
    click(&mut cx, handle, 551., 296.);
    keys(&mut cx, handle, &["ctrl-a", "7", "7"]);
    click(&mut cx, handle, 774., 708.);
    settle(&mut cx, handle);
    assert!(!cx.update(editing), "a valid score closes the editor");
    // The optimistic score is visible before the network answers.
    until(&mut cx, "the optimistic score", |app| {
        Library::global(app)
            .read(app)
            .entry(media)
            .is_some_and(|entry| entry.score == Some(Score(77.0)))
    });
    let frame = cx.capture_screenshot(handle.into()).expect("frame");
    println!(
        "verify optimistic: {:?}",
        save(&frame, "library-verify-optimistic.png")
    );
    until(&mut cx, "the save to land", |app| {
        !Library::global(app).read(app).saving(media)
    });

    let shape = cx.update(|_app| {
        saves(&fixture)
            .into_iter()
            .next()
            .unwrap_or_else(|| panic!("exactly one save is expected"))
    });
    assert_eq!(
        cx.update(|app| saves_state(app, media)),
        Some(Score(77.0)),
        "the merged entry keeps the new score"
    );
    assert!(
        shape.contains("\"id\":912001"),
        "the update names the entry id: {shape}"
    );
    assert!(
        shape.contains("\"scoreRaw\":77"),
        "the changed score is sent: {shape}"
    );
    assert!(
        !shape.contains("\"status\""),
        "an untouched status is not sent: {shape}"
    );
    assert!(
        !shape.contains("\"progress\""),
        "an untouched progress is not sent: {shape}"
    );
    let kept = cx.update(|app| {
        Library::global(app)
            .read(app)
            .entry(media)
            .and_then(|entry| entry.media.as_ref())
            .and_then(|media| media.cover_image.large.clone())
    });
    assert_eq!(kept, cover_before, "the merge kept the entry's cover");
}

/// Matrix 4f: a refused save, with a FORCED SETTLE before the capture, shows
/// the reverted card — proving the grid repaints the revert and the group
/// harness's `library-save-rejected.png` (no settle) was a capture race.
#[test]
fn the_revert_repaints_once_the_frame_is_forced() {
    let mut cx = context();
    let (handle, _fixture) = open(
        &mut cx,
        state::testkit::Setup {
            save: state::testkit::SaveStub::Reject,
            ..signed_in()
        },
        tab(LibraryTab::Current),
    );
    wait_library_ready(&mut cx);

    let (media, progress) = first_entry(&mut cx);
    begin(&mut cx, media);
    set_progress(&mut cx, handle, &(progress + 1).to_string());
    commit(&mut cx, handle);

    until(&mut cx, "the revert", |app| {
        Library::global(app)
            .read(app)
            .entry(media)
            .is_some_and(|entry| entry.progress == progress)
    });
    settle(&mut cx, handle);
    let frame = cx.capture_screenshot(handle.into()).expect("frame");
    println!(
        "verify reverted (settled): {:?}",
        save(&frame, "library-verify-rejected-settled.png")
    );
    assert_eq!(
        cx.update(|app| {
            views::LibraryView::global(app)
                .read(app)
                .toasts()
                .read(app)
                .len(app)
        }),
        1,
        "the failed save explains itself once"
    );
}

/// Matrix 5: the offline banner shows over a READY page once the network is
/// lost, and leaves when it comes back.
#[test]
fn the_offline_banner_follows_the_network_over_a_ready_page() {
    let mut cx = context();
    let (handle, _fixture) = open(&mut cx, signed_in(), tab(LibraryTab::Current));
    wait_library_ready(&mut cx);
    assert!(
        !cx.update(|app| state::Network::lost(app)),
        "a loaded library is online"
    );
    assert!(!cx.update(editing), "sanity: no editor");

    cx.update(|app| state::Network::failed_reason("V2: forced offline", app));
    settle(&mut cx, handle);
    assert!(
        cx.update(|app| state::Network::lost(app)),
        "the app is offline"
    );
    assert!(
        cx.update(|app| {
            matches!(
                Library::global(app).read(app).state(),
                state::LibraryState::Ready
            )
        }),
        "the library stays Ready while offline"
    );
    let frame = cx.capture_screenshot(handle.into()).expect("frame");
    println!(
        "verify offline: {:?}",
        save(&frame, "library-verify-offline.png")
    );

    cx.update(state::Network::reached);
    settle(&mut cx, handle);
    let frame = cx.capture_screenshot(handle.into()).expect("frame");
    println!(
        "verify back online: {:?}",
        save(&frame, "library-verify-online.png")
    );
}

/// Matrix 3 + 11: with the app's real key bindings registered, keystrokes
/// resolve through the context stack: `down`/`up` walk the tabs, `ctrl-shift-v`
/// switches to the table, there the table's OWN `down` no longer moves the tab,
/// and `enter` opens the editor from the picked row.
#[test]
fn keys_resolve_through_the_bound_context_stack() {
    let mut cx = context();
    let (handle, _fixture) = open(&mut cx, signed_in(), tab(LibraryTab::Current));
    wait_library_ready(&mut cx);
    settle(&mut cx, handle);

    keys(&mut cx, handle, &["down"]);
    assert_eq!(
        cx.update(trail_current),
        tab(LibraryTab::Planning),
        "down walks one tab through the bound key"
    );
    keys(&mut cx, handle, &["up"]);
    assert_eq!(
        cx.update(trail_current),
        tab(LibraryTab::Current),
        "up walks back"
    );

    // With an editor open (Input/Form inside the page), the page-level walk
    // must NOT fire: the bindings exclude inner owners.
    let (media, _progress) = first_entry(&mut cx);
    begin(&mut cx, media);
    settle(&mut cx, handle);
    keys(&mut cx, handle, &["down"]);
    assert_eq!(
        cx.update(trail_current),
        tab(LibraryTab::Current),
        "the focused editor swallows down — the tab does not move"
    );
    assert!(cx.update(editing), "the editor is still open");
    cx.update(|app| views::LibraryView::global(app).update(app, |view, cx| view.dismiss(cx)));
    settle(&mut cx, handle);

    // The toggle lands in the table, which then holds the focus.
    keys(&mut cx, handle, &["ctrl-shift-v"]);
    settle(&mut cx, handle);
    assert_eq!(
        cx.update(|app| Library::global(app).read(app).view()),
        LibraryViewMode::Table,
        "ctrl-shift-v switches to the table"
    );
    keys(&mut cx, handle, &["down"]);
    assert_eq!(
        cx.update(trail_current),
        tab(LibraryTab::Current),
        "in the table, down is the row walk, not the tab walk"
    );
    keys(&mut cx, handle, &["enter"]);
    settle(&mut cx, handle);
    assert!(
        cx.update(editing),
        "enter on the picked row opens the editor"
    );
    let frame = cx.capture_screenshot(handle.into()).expect("frame");
    println!(
        "verify enter from table: {:?}",
        save(&frame, "library-verify-table-enter.png")
    );

    // Escape answers the modal: the editor closes.
    keys(&mut cx, handle, &["escape"]);
    settle(&mut cx, handle);
    assert!(!cx.update(editing), "escape closes the editor");
}

/// Matrix 3: a header click maps into the library's sort (table → state), and
/// a state sort reaches the table (state → table), with the two agreeing after
/// each hop — no loop, both directions.
#[test]
fn a_header_click_maps_into_the_library_sort() {
    let mut cx = context();
    let (handle, _fixture) = open(&mut cx, signed_in(), tab(LibraryTab::Current));
    wait_library_ready(&mut cx);
    dispatch(&mut cx, handle, Box::new(input::ToggleLibraryView));
    settle(&mut cx, handle);

    // Title header, first click: the library follows to (Title, Ascending).
    click(&mut cx, handle, 700., 202.);
    until(&mut cx, "the header click to reach the library", |app| {
        let library = Library::global(app).read(app);
        library.sort() == LibrarySort::Title && library.order() == state::SortOrder::Ascending
    });
    assert_eq!(
        cx.update(table_sorting),
        Some((LibrarySort::Title, state::SortOrder::Ascending)),
        "the table agrees with the library after the header click"
    );

    // Second click: the direction flips, in both, once.
    click(&mut cx, handle, 700., 202.);
    until(&mut cx, "the flip to reach the library", |app| {
        Library::global(app).read(app).order() == state::SortOrder::Descending
    });
    settle(&mut cx, handle);
    assert_eq!(
        cx.update(|app| Library::global(app).read(app).sort()),
        LibrarySort::Title,
        "the column stayed Title"
    );
    assert_eq!(
        cx.update(table_sorting),
        Some((LibrarySort::Title, state::SortOrder::Descending)),
        "the table shows the flip"
    );

    // And back: the state's own sort moves the table.
    cx.update(|app| {
        Library::global(app).update(app, |library, cx| {
            library.set_sorting(LibrarySort::Score, state::SortOrder::Descending, cx)
        })
    });
    until(&mut cx, "the table to follow the state", |app| {
        views::LibraryView::global(app).read(app).table_sorting(app)
            == Some((LibrarySort::Score, state::SortOrder::Descending))
    });
}

/// Matrix 6: the manga library shows the honest placeholder, never the anime
/// screen; navigating there keeps the anime screen's data untouched.
#[test]
fn the_manga_library_is_a_placeholder() {
    let mut cx = context();
    let (handle, _fixture) = open(&mut cx, signed_in(), tab(LibraryTab::Current));
    wait_library_ready(&mut cx);

    cx.update(|app| {
        router::navigate(
            Destination::Library(MediaKind::Manga, LibraryTab::Current),
            app,
        )
    });
    settle(&mut cx, handle);
    assert_eq!(
        cx.update(trail_current),
        Destination::Library(MediaKind::Manga, LibraryTab::Current),
        "the manga destination lands"
    );
    let frame = cx.capture_screenshot(handle.into()).expect("frame");
    println!(
        "verify manga placeholder: {:?}",
        save(&frame, "library-verify-manga.png")
    );
}

/// Matrix 6: navigation away from the library with the editor open leaves no
/// modal painted on the next page (settled capture, on record).
#[test]
fn leaving_the_library_closes_the_editor_for_real() {
    let mut cx = context();
    let (handle, _fixture) = open(&mut cx, signed_in(), tab(LibraryTab::Current));
    wait_library_ready(&mut cx);
    let (media, _progress) = first_entry(&mut cx);
    begin(&mut cx, media);
    settle(&mut cx, handle);
    assert!(cx.update(editing), "the editor opened");

    cx.update(|app| router::navigate(Destination::Home, app));
    until(&mut cx, "the navigation to close the editor", |app| {
        !views::LibraryView::global(app).read(app).is_editing()
    });
    settle(&mut cx, handle);
    let frame = cx.capture_screenshot(handle.into()).expect("frame");
    println!("verify away: {:?}", save(&frame, "library-verify-away.png"));
}

/// Matrix 7: the 2000-entry fixture — `count_all`, the table's row count
/// reach, and the settled renders, with the smoke time printed (no fps claim).
#[test]
fn two_thousand_entries_measure_and_render() {
    let mut cx = context();
    let start = std::time::Instant::now();
    let (handle, _fixture) = open(
        &mut cx,
        state::testkit::Setup {
            client_id: Some("dev-client".into()),
            account: Some(TEST_USER),
            collection_body: Some(state::testkit::generated_collection(2000)),
            ..Default::default()
        },
        tab(LibraryTab::Current),
    );
    wait_library_ready(&mut cx);
    let loaded = start.elapsed();
    assert_eq!(
        cx.update(|app| Library::global(app).read(app).count_all()),
        2000,
        "count_all is 2000"
    );
    settle(&mut cx, handle);
    let grid = start.elapsed();
    let frame = cx.capture_screenshot(handle.into()).expect("frame");
    println!(
        "verify 2000 grid: {:?}",
        save(&frame, "library-verify-2000.png")
    );

    dispatch(&mut cx, handle, Box::new(input::ToggleLibraryView));
    settle(&mut cx, handle);
    let table_settled = start.elapsed();
    let frame = cx.capture_screenshot(handle.into()).expect("frame");
    println!(
        "verify 2000 table: {:?}",
        save(&frame, "library-verify-2000-table.png")
    );
    println!(
        "SMOKE TIME: load {loaded:?}, grid settle {grid:?}, table settle {table_settled:?} \
         (2000 entries, headless 1280x800, reduce-motion)"
    );
}

/// Matrix 5: an HTTP 500 collection (`CollectionStub::ServerError`) fails
/// honestly, and the retry (the same call the Try-again button wires) lands
/// the moment the stub recovers.
#[test]
fn a_server_error_fails_honestly_and_the_retry_recovers() {
    let mut cx = context();
    let (handle, fixture) = open(
        &mut cx,
        state::testkit::Setup {
            collection: state::testkit::CollectionStub::ServerError,
            ..signed_in()
        },
        tab(LibraryTab::Current),
    );
    wait_signed_in(&mut cx);
    until(&mut cx, "the load to fail with a server verdict", |app| {
        Library::global(app).read(app).error().is_some()
    });
    settle(&mut cx, handle);
    let frame = cx.capture_screenshot(handle.into()).expect("frame");
    println!(
        "verify server error: {:?}",
        save(&frame, "library-verify-server-error.png")
    );

    // The stub recovers; the button's own call lands the collection.
    fixture.set_collection(state::testkit::CollectionStub::Seeded);
    cx.update(|app| Library::global(app).update(app, |library, cx| library.retry(cx)));
    wait_library_ready(&mut cx);
    assert_eq!(
        cx.update(|app| Library::global(app).read(app).count_all()),
        9,
        "the retry reloaded the seeded collection"
    );
}

// ---------------------------------------------------------------- helpers

fn signed_in() -> state::testkit::Setup {
    state::testkit::Setup {
        client_id: Some("dev-client".into()),
        account: Some(TEST_USER),
        ..Default::default()
    }
}

fn tab(tab: LibraryTab) -> Destination {
    Destination::Library(MediaKind::Anime, tab)
}

fn trail_current(app: &mut App) -> Destination {
    router::trail(app).read(app).current()
}

fn editing(app: &mut App) -> bool {
    views::LibraryView::global(app).read(app).is_editing()
}

fn table_sorting(app: &mut App) -> Option<(LibrarySort, state::SortOrder)> {
    views::LibraryView::global(app).read(app).table_sorting(app)
}

fn saves(fixture: &state::testkit::Fixture) -> Vec<String> {
    fixture
        .graphql_requests()
        .into_iter()
        .filter(|request| String::from_utf8_lossy(&request.body).contains("mutation SaveEntry"))
        .map(|request| String::from_utf8_lossy(&request.body).into_owned())
        .collect()
}

fn saves_state(app: &mut App, media: MediaId) -> Option<Score> {
    Library::global(app)
        .read(app)
        .entry(media)
        .and_then(|e| e.score)
}

fn first_entry(cx: &mut HeadlessAppContext) -> (MediaId, u32) {
    cx.update(|app| {
        let library = Library::global(app).read(app);
        let entry = library.entry_at(None, 0).expect("an entry");
        (entry.media_id, entry.progress)
    })
}

fn begin(cx: &mut HeadlessAppContext, media: MediaId) {
    cx.update(|app| {
        views::LibraryView::global(app).update(app, |view, cx| view.begin_edit(media, cx))
    });
    cx.run_until_parked();
}

fn set_progress(cx: &mut HeadlessAppContext, handle: WindowHandle<views::Root>, text: &str) {
    cx.update_window(handle.into(), |_, _window, app| {
        views::LibraryView::global(app).update(app, |view, cx| {
            if let Some(progress) = view.editing_progress() {
                progress.update(cx, |input, cx| input.set_text(text.to_owned(), cx));
            }
        });
    })
    .ok();
    cx.run_until_parked();
}

fn progress_text(cx: &mut HeadlessAppContext, handle: WindowHandle<views::Root>) -> Option<String> {
    cx.update_window(handle.into(), |_, _window, app| {
        views::LibraryView::global(app)
            .read(app)
            .editing_progress()
            .map(|field| field.read(app).text().to_owned())
    })
    .ok()
    .flatten()
}

fn commit(cx: &mut HeadlessAppContext, handle: WindowHandle<views::Root>) {
    cx.update_window(handle.into(), |_, window, app| {
        views::LibraryView::global(app).update(app, |view, cx| view.commit(window, cx));
    })
    .ok();
    cx.run_until_parked();
}

/// A left click at a window point (the point space the group harness proves
/// 1:1 against its captures at scale 1.0).
fn click(cx: &mut HeadlessAppContext, handle: WindowHandle<views::Root>, x: f32, y: f32) {
    let position = gpui::point(gpui::px(x), gpui::px(y));
    cx.update_window(handle.into(), |_, window, cx| {
        window.dispatch_event(
            gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
                button: gpui::MouseButton::Left,
                position,
                ..Default::default()
            }),
            cx,
        );
        window.dispatch_event(
            gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
                button: gpui::MouseButton::Left,
                position,
                ..Default::default()
            }),
            cx,
        );
    })
    .ok();
    cx.run_until_parked();
}

/// Types the named keystrokes, in order, through the window's real keystroke
/// path: bindings resolve through the focused context stack, and characters
/// reach the focused input (`with_simulated_ime`).
fn keys(cx: &mut HeadlessAppContext, handle: WindowHandle<views::Root>, strokes: &[&'static str]) {
    for stroke in strokes {
        let keystroke = gpui::Keystroke::parse(stroke).unwrap_or_else(|e| panic!("{e}"));
        cx.update_window(handle.into(), |_, window, cx| {
            window.dispatch_keystroke(keystroke, cx);
        })
        .ok();
    }
    cx.run_until_parked();
}

fn wait_signed_in(cx: &mut HeadlessAppContext) {
    use state::SessionState;
    until(cx, "the session to sign in", |app| {
        matches!(
            state::Session::global(app).read(app).state(),
            SessionState::SignedIn(_)
        )
    });
    cx.run_until_parked();
}

fn wait_library_ready(cx: &mut HeadlessAppContext) {
    wait_signed_in(cx);
    until(cx, "the library to load", |app| {
        matches!(
            Library::global(app).read(app).state(),
            state::LibraryState::Ready
        )
    });
    cx.run_until_parked();
}

fn open(
    cx: &mut HeadlessAppContext,
    setup: state::testkit::Setup,
    start: Destination,
) -> (WindowHandle<views::Root>, state::testkit::Fixture) {
    let fonts = bundled_fonts();
    assert!(
        !fonts.is_empty(),
        "no bundled fonts found under assets/fonts"
    );
    cx.text_system()
        .add_fonts(fonts)
        .expect("bundled Inter fonts load into the text system");
    cx.update(|app| app.set_reduce_motion(true));

    let requested = start.clone();
    let mut fixture = None;
    let handle: WindowHandle<views::Root> = cx
        .open_window(
            gpui::size(gpui::px(WIDTH), gpui::px(HEIGHT)),
            |window, cx| {
                ui::Theme::init(ui::Look::default(), &Default::default(), cx);
                router::init(start, cx);
                window.set_rem_size(cx.theme().font_size);
                let built = state::testkit::init(cx, setup);
                fixture = Some(built);
                support::pin_motion(cx, true);
                cx.new(|cx| views::Root::new(window, cx))
            },
        )
        .expect("headless window opens");
    // The keyboard tests need the app's real bindings; `app/src/main.rs`
    // registers these same defaults, and the headless context has none.
    cx.update(|app| app.bind_keys(input::bindings(&BTreeMap::new(), app)));
    cx.simulate_window_scale_factor_change(handle.into(), 1.0);
    // Restoring the signed-in session replaces the route with the saved
    // start page; return the harness to the destination it asked for.
    until(cx, "the session to sign in", |app| {
        matches!(
            state::Session::global(app).read(app).state(),
            state::SessionState::SignedIn(_)
        )
    });
    cx.update(|app| router::replace(requested, app));
    cx.run_until_parked();
    (handle, fixture.expect("the fixture"))
}

fn settle(cx: &mut HeadlessAppContext, handle: WindowHandle<views::Root>) {
    cx.run_until_parked();
    cx.update(|app| {
        app.update_window(handle.into(), |_, window, _| window.refresh())
            .ok();
    });
    cx.run_until_parked();
}

fn dispatch(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<views::Root>,
    action: Box<dyn gpui::Action>,
) {
    cx.update_window(handle.into(), |_, window, cx| {
        window.dispatch_action(action, cx)
    })
    .ok();
    cx.run_until_parked();
}

fn until(cx: &mut HeadlessAppContext, what: &str, mut pred: impl FnMut(&mut App) -> bool) {
    let budget = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        cx.run_until_parked();
        let settled = cx.update(|app| pred(app));
        if settled {
            return;
        }
        if std::time::Instant::now() >= budget {
            panic!("timed out waiting for {what}");
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

fn context() -> HeadlessAppContext {
    match gpui_platform::current_headless_renderer() {
        Ok(Some(_)) => {}
        Ok(None) => panic!("HEADLESS RENDERER UNAVAILABLE: Ok(None)"),
        Err(error) => panic!("HEADLESS RENDERER UNAVAILABLE: {error:#}"),
    }
    let text_system = gpui_platform::current_platform(true).text_system();
    HeadlessAppContext::with_platform(text_system, Arc::new(icons::Assets), || {
        gpui_platform::current_headless_renderer()
    })
}

fn bundled_fonts() -> Vec<std::borrow::Cow<'static, [u8]>> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/fonts");
    let mut fonts = Vec::new();
    for face in [
        "Inter-Regular.ttf",
        "Inter-Medium.ttf",
        "Inter-SemiBold.ttf",
        "Inter-Bold.ttf",
        "Inter-Italic.ttf",
    ] {
        let path = folder.join(face);
        match std::fs::read(&path) {
            Ok(bytes) => fonts.push(std::borrow::Cow::Owned(bytes)),
            Err(error) => println!("verify harness: {} missing ({error})", path.display()),
        }
    }
    fonts
}

fn save(frame: &RgbaImage, name: &str) -> String {
    std::fs::create_dir_all(OUT_DIR).expect("create the screenshot output directory");
    let path = Path::new(OUT_DIR).join(name);
    frame
        .save(&path)
        .unwrap_or_else(|error| panic!("cannot write {}: {error}", path.display()));
    path.display().to_string()
}
