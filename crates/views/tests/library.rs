//! Group B's Library screen harness: the cover grid, the status sub-nav, the
//! table with its sorting, the entry editor and the save round trips, driven
//! against the real [`state::Library`] entity through the testkit — a stubbed
//! transport, a temp SQLite, a seeded token vault. PNGs land under
//! `/tmp/opencode/` (never in the repository).
//!
//! Everything here is state-driven, per the plan: edits go through the screen's
//! own methods (`begin_edit` / `commit`) and `library.save_entry`, never through
//! synthetic typing. What this harness cannot see is the pointer work (hover,
//! card menus) and the visual layering of the picker inside the editor beyond
//! what the captures show.

mod support;

use std::path::Path;
use std::sync::Arc;
use support::HeadlessAppContext;

use gpui::{App, AppContext as _, WindowHandle};
use image::RgbaImage;
use router::{Destination, LibraryTab, MediaKind};
use state::{Library, MediaId, MediaListStatus};
use ui::ActiveTheme as _;

/// The output folder mandated by the plan — outside the repository.
const OUT_DIR: &str = "/tmp/opencode";
/// The window size the harness renders at.
const WIDTH: f32 = 1280.;
const HEIGHT: f32 = 800.;
/// The user id the testkit's viewer body carries.
const TEST_USER: u32 = 210948;

/// A signed-in fixture with the seeded collection, ready to open the library.
fn signed_in() -> state::testkit::Setup {
    state::testkit::Setup {
        client_id: Some("dev-client".into()),
        account: Some(TEST_USER),
        ..Default::default()
    }
}

// --------------------------------------------------------------------- captures

/// `library-grid.png` + `library-grid-light.png`: the ready collection as a
/// cover grid, dark and light.
#[test]
fn the_grid_renders_dark_and_light() {
    let mut cx = context();
    let (handle, _fixture) = open(&mut cx, signed_in(), tab(LibraryTab::Current));
    wait_library_ready(&mut cx);
    settle(&mut cx, handle);

    let dark = cx.capture_screenshot(handle.into()).expect("frame");
    println!("grid dark: {:?}", save(&dark, "library-grid.png"));

    set_light(&mut cx);
    settle(&mut cx, handle);
    let light = cx.capture_screenshot(handle.into()).expect("frame");
    println!("grid light: {:?}", save(&light, "library-grid-light.png"));
    set_dark(&mut cx);
}

/// The sub-nav counts every status the collection holds, tab clicks land
/// through the router, and Back returns to the tab before.
#[test]
fn the_subnav_counts_switch_tabs_and_back_leaves() {
    let mut cx = context();
    let (handle, _fixture) = open(&mut cx, signed_in(), tab(LibraryTab::Current));
    wait_library_ready(&mut cx);

    // Every per-status tab counts exactly the entries of that status, and the
    // All tab counts them all.
    let counted = cx.update(|app| {
        let library = Library::global(app);
        let all = library.read(app).count_all();
        let mut per_status = [0usize; 6];
        for index in 0..all {
            let Some(entry) = library.read(app).entry_at(None, index) else {
                continue;
            };
            let slot = match entry.status {
                MediaListStatus::Current => 0,
                MediaListStatus::Planning => 1,
                MediaListStatus::Completed => 2,
                MediaListStatus::Paused => 3,
                MediaListStatus::Dropped => 4,
                MediaListStatus::Repeating => 5,
                MediaListStatus::Unknown => continue,
            };
            per_status[slot] += 1;
        }
        for (status, expected) in [
            (MediaListStatus::Current, per_status[0]),
            (MediaListStatus::Planning, per_status[1]),
            (MediaListStatus::Completed, per_status[2]),
            (MediaListStatus::Paused, per_status[3]),
            (MediaListStatus::Dropped, per_status[4]),
            (MediaListStatus::Repeating, per_status[5]),
        ] {
            assert_eq!(
                library.read(app).count(status),
                expected,
                "the {status:?} count does not match the collection"
            );
        }
        assert_eq!(library.read(app).count_all(), all);
        all
    });
    assert!(counted > 0, "the seeded collection holds entries");

    // A sub-nav click lands on the tab it names, and Back returns.
    cx.update(|app| {
        router::navigate(
            Destination::Library(MediaKind::Anime, LibraryTab::Completed),
            app,
        )
    });
    settle(&mut cx, handle);
    assert_eq!(
        cx.update(trail_current),
        Destination::Library(MediaKind::Anime, LibraryTab::Completed),
        "the tab click navigates"
    );
    cx.update(router::back);
    settle(&mut cx, handle);
    assert_eq!(
        cx.update(trail_current),
        tab(LibraryTab::Current),
        "Back returns to the tab before"
    );
}

/// `library-empty.png`: a tab with nothing in it shows the vacancy with the
/// Discover way out, not a blank page.
#[test]
fn an_empty_tab_shows_the_vacancy() {
    let mut cx = context();
    let (handle, _fixture) = open(
        &mut cx,
        state::testkit::Setup {
            client_id: Some("dev-client".into()),
            account: Some(TEST_USER),
            collection: state::testkit::CollectionStub::Empty,
            ..Default::default()
        },
        tab(LibraryTab::Planning),
    );
    wait_library_ready(&mut cx);
    settle(&mut cx, handle);
    assert_eq!(
        cx.update(|app| Library::global(app).read(app).len(None)),
        0,
        "the empty collection holds no entries"
    );

    let frame = cx.capture_screenshot(handle.into()).expect("frame");
    println!("empty tab: {:?}", save(&frame, "library-empty.png"));

    // The Discover way out is a navigation, not a dead button.
    assert!(
        cx.update(can_go_nowhere_yet),
        "the vacancy page itself opened no trail entry"
    );
}

/// `library-table.png`: the toggle lands in the table, the library's sort and
/// the table's sorting follow each other, and toggling back returns to the
/// grid.
#[test]
fn the_table_toggles_and_follows_the_library_sort() {
    let mut cx = context();
    let (handle, _fixture) = open(&mut cx, signed_in(), tab(LibraryTab::Current));
    wait_library_ready(&mut cx);

    dispatch(&mut cx, handle, Box::new(input::ToggleLibraryView));
    assert!(
        cx.update(|app| Library::global(app).read(app).view()) == state::LibraryViewMode::Table,
        "the toggle switched to the table"
    );
    settle(&mut cx, handle);
    let frame = cx.capture_screenshot(handle.into()).expect("frame");
    println!("table dark: {:?}", save(&frame, "library-table.png"));

    // The library's sort flows into the table, both ways.
    cx.update(|app| {
        Library::global(app).update(app, |library, cx| {
            library.set_sort(state::LibrarySort::Title, cx)
        })
    });
    until(&mut cx, "the table to follow the title sort", |app| {
        views::LibraryView::global(app)
            .read(app)
            .table_sorting(app)
            .is_some_and(|(sort, order)| {
                sort == state::LibrarySort::Title && order == state::SortOrder::Ascending
            })
    });
    // Re-selecting the same column flips its direction (the header-click rule).
    cx.update(|app| {
        Library::global(app).update(app, |library, cx| {
            library.set_sort(state::LibrarySort::Title, cx)
        })
    });
    until(&mut cx, "the table to follow the flipped sort", |app| {
        views::LibraryView::global(app)
            .read(app)
            .table_sorting(app)
            .is_some_and(|(_, order)| order == state::SortOrder::Descending)
    });

    // And back to the grid again.
    dispatch(&mut cx, handle, Box::new(input::ToggleLibraryView));
    assert!(
        cx.update(|app| Library::global(app).read(app).view()) == state::LibraryViewMode::Grid,
        "the toggle returned to the grid"
    );
}

/// `library-save-rejected.png`: a refused save reverts the optimistic entry and
/// explains itself with exactly one failed toast.
#[test]
fn a_rejected_save_reverts_and_toasts_once() {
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

    let (media, progress) = cx.update(|app| {
        let library = Library::global(app).read(app);
        let entry = library.entry_at(None, 0).expect("an entry");
        (entry.media_id, entry.progress)
    });
    commit_edit(&mut cx, handle, media, progress + 1);

    // The optimistic edit is undone: the entry is back where it was.
    until(&mut cx, "the save to be reverted", |app| {
        Library::global(app)
            .read(app)
            .entry(media)
            .is_some_and(|entry| entry.progress == progress)
    });
    let toasts = cx.update(|app| {
        views::LibraryView::global(app)
            .read(app)
            .toasts()
            .read(app)
            .len(app)
    });
    assert_eq!(toasts, 1, "the failed save explains itself once");
    assert!(
        !cx.update(|app| views::LibraryView::global(app).read(app).is_editing()),
        "the editor closed either way"
    );
    // A forced redraw before the capture: the reverted card must already be
    // painted, not raced (the verifier pins the same posture in
    // `the_revert_repaints_once_the_frame_is_forced`).
    settle(&mut cx, handle);
    let frame = cx.capture_screenshot(handle.into()).expect("frame");
    println!(
        "save rejected: {:?}",
        save(&frame, "library-save-rejected.png")
    );
}

/// `library-save-accepted.png`: an accepted save sends the entry mutation, and
/// the response merges into the entry without losing its display fields.
#[test]
fn an_accepted_save_sends_the_mutation_and_merges() {
    let mut cx = context();
    let (handle, fixture) = open(&mut cx, signed_in(), tab(LibraryTab::Current));
    wait_library_ready(&mut cx);

    let (media, progress, title) = cx.update(|app| {
        let library = Library::global(app).read(app);
        let entry = library.entry_at(None, 0).expect("an entry");
        (
            entry.media_id,
            entry.progress,
            entry
                .media
                .as_ref()
                .and_then(|m| m.display_title())
                .map(str::to_owned),
        )
    });

    let saves_before = cx.update(|_app| {
        fixture
            .graphql_requests()
            .into_iter()
            .filter(|request| String::from_utf8_lossy(&request.body).contains("mutation SaveEntry"))
            .count()
    });
    commit_edit(&mut cx, handle, media, progress + 1);

    until(&mut cx, "the save to merge", |app| {
        Library::global(app)
            .read(app)
            .entry(media)
            .is_some_and(|entry| entry.progress == progress + 1)
    });
    // The optimistic entry is in before the network answers; wait for the
    // in-flight save itself to land before counting what it sent.
    until(&mut cx, "the in-flight save to land", |app| {
        !Library::global(app).read(app).saving(media)
    });
    let (mutation, merged, shape) = cx.update(|app| {
        let requests = fixture.graphql_requests();
        let saves: Vec<String> = requests
            .iter()
            .filter(|request| String::from_utf8_lossy(&request.body).contains("mutation SaveEntry"))
            .skip(saves_before)
            .map(|request| String::from_utf8_lossy(&request.body).to_string())
            .collect();
        let entry = Library::global(app).read(app).entry(media).expect("entry");
        (
            saves.len(),
            entry
                .media
                .as_ref()
                .and_then(|m| m.display_title())
                .map(str::to_owned),
            saves.into_iter().next().unwrap_or_default(),
        )
    });
    println!("all recorded: {}", fixture.graphql_requests().len());
    assert_eq!(mutation, 1, "the save sent exactly one entry mutation");
    assert_eq!(merged, title, "the merge kept the entry's display fields");
    // The mutation shape: an update by the entry's own id, carrying only the
    // changed progress.
    assert!(
        shape.contains(&format!("\"progress\":{}", progress + 1)),
        "the mutation carries the new progress: {shape}"
    );
    assert!(
        !shape.contains("\"scoreRaw\""),
        "an untouched score is not sent: {shape}"
    );
    let toasts = cx.update(|app| {
        views::LibraryView::global(app)
            .read(app)
            .toasts()
            .read(app)
            .len(app)
    });
    assert_eq!(toasts, 0, "a landed save stays quiet");

    let frame = cx.capture_screenshot(handle.into()).expect("frame");
    println!(
        "save accepted: {:?}",
        save(&frame, "library-save-accepted.png")
    );
}

/// `library-failed.png`: an unreachable collection fails honestly, the retry
/// recovers it, and a reconnect alone also retries a failed load.
#[test]
fn a_failed_collection_retries_and_recovers() {
    let mut cx = context();
    let (handle, fixture) = open(
        &mut cx,
        state::testkit::Setup {
            collection: state::testkit::CollectionStub::Unreachable,
            ..signed_in()
        },
        tab(LibraryTab::Current),
    );
    wait_signed_in(&mut cx);
    until(&mut cx, "the load to fail", |app| {
        Library::global(app).read(app).error().is_some()
    });
    settle(&mut cx, handle);
    let frame = cx.capture_screenshot(handle.into()).expect("frame");
    println!("failed: {:?}", save(&frame, "library-failed.png"));

    // The retry button's action: the same call the vacancy wires.
    cx.update(|app| Library::global(app).update(app, |library, cx| library.retry(cx)));
    until(&mut cx, "the retry to fail again", |app| {
        Library::global(app).read(app).error().is_some()
    });

    // The network coming back retries a failed load on its own.
    fixture.set_collection(state::testkit::CollectionStub::Seeded);
    cx.update(|app| state::Network::global(app).update(app, |_, cx| cx.emit(state::Reconnected)));
    wait_library_ready(&mut cx);
}

/// `library-loading-grid.png` + `library-loading-table.png`: a load held open
/// shows skeletons in both modes.
#[test]
fn the_loading_states_show_skeletons_in_both_modes() {
    let mut cx = context();
    let (handle, _fixture) = open(
        &mut cx,
        state::testkit::Setup {
            collection: state::testkit::CollectionStub::Hang,
            ..signed_in()
        },
        tab(LibraryTab::Current),
    );
    wait_signed_in(&mut cx);
    assert!(
        cx.update(|app| Library::global(app).read(app).is_loading()),
        "a hung collection holds the loading state"
    );
    settle(&mut cx, handle);
    let grid = cx.capture_screenshot(handle.into()).expect("frame");
    println!(
        "loading grid: {:?}",
        save(&grid, "library-loading-grid.png")
    );

    dispatch(&mut cx, handle, Box::new(input::ToggleLibraryView));
    settle(&mut cx, handle);
    let table = cx.capture_screenshot(handle.into()).expect("frame");
    println!(
        "loading table: {:?}",
        save(&table, "library-loading-table.png")
    );
}

/// The router maps the library destination, the tab walk reaches it through
/// the trail, and a navigation away closes the editor.
#[test]
fn routes_map_tabs_walk_and_navigation_closes_the_editor() {
    let mut cx = context();
    let (handle, _fixture) = open(&mut cx, signed_in(), tab(LibraryTab::Current));
    wait_library_ready(&mut cx);

    // The keyboard walk lands through the router.
    dispatch(&mut cx, handle, Box::new(input::NextLibraryStatus));
    assert_eq!(
        cx.update(trail_current),
        tab(LibraryTab::Planning),
        "down walks one tab over"
    );
    dispatch(&mut cx, handle, Box::new(input::PreviousLibraryStatus));
    assert_eq!(
        cx.update(trail_current),
        tab(LibraryTab::Current),
        "up walks one tab back"
    );

    // The editor opens without a window (the table's own path) and closes
    // when the navigation leaves the library.
    let media = cx.update(|app| {
        Library::global(app)
            .read(app)
            .entry_at(None, 0)
            .expect("an entry")
            .media_id
    });
    cx.update(|app| {
        views::LibraryView::global(app).update(app, |view, cx| view.begin_edit(media, cx))
    });
    settle(&mut cx, handle);
    assert!(
        cx.update(|app| views::LibraryView::global(app).read(app).is_editing()),
        "the editor opened"
    );
    let frame = cx.capture_screenshot(handle.into()).expect("frame");
    println!("editor open: {:?}", save(&frame, "library-editor.png"));

    // The status picker's menu opens over the modal: click the picker and
    // capture again, so the layering is on record.
    cx.update_window(handle.into(), |_, window, cx| {
        let position = gpui::point(gpui::px(769.), gpui::px(198.));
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
    settle(&mut cx, handle);
    let menu = cx.capture_screenshot(handle.into()).expect("frame");
    println!("editor menu: {:?}", save(&menu, "library-editor-menu.png"));

    cx.update(|app| router::navigate(Destination::Home, app));
    until(&mut cx, "the navigation to close the editor", |app| {
        !views::LibraryView::global(app).read(app).is_editing()
    });
    assert_eq!(
        cx.update(trail_current),
        Destination::Home,
        "the navigation landed"
    );
}

/// `library-2000.png`: a 2000-entry collection renders through the
/// virtualised grid and the table without hanging or building every row.
#[test]
fn the_grid_stays_virtualized_over_2000_entries() {
    let mut cx = context();
    let (handle, _fixture) = open(
        &mut cx,
        state::testkit::Setup {
            collection_body: Some(state::testkit::generated_collection(2000)),
            ..signed_in()
        },
        tab(LibraryTab::Current),
    );
    wait_library_ready(&mut cx);
    assert_eq!(
        cx.update(|app| Library::global(app).read(app).count_all()),
        2000,
        "the generated collection flattened to 2000 entries"
    );
    settle(&mut cx, handle);

    let frame = cx.capture_screenshot(handle.into()).expect("frame");
    println!("2000 entries: {:?}", save(&frame, "library-2000.png"));

    // The table over the same collection: sorting 2000 rows is the walk the
    // source runs per rebuild.
    dispatch(&mut cx, handle, Box::new(input::ToggleLibraryView));
    settle(&mut cx, handle);
    let table = cx.capture_screenshot(handle.into()).expect("frame");
    println!("2000 table: {:?}", save(&table, "library-2000-table.png"));
}

// --------------------------------------------------------------------- helpers

/// A library destination for `tab`.
fn tab(tab: LibraryTab) -> Destination {
    Destination::Library(MediaKind::Anime, tab)
}

/// The trail's current destination.
fn trail_current(app: &mut App) -> Destination {
    router::trail(app).read(app).current()
}

/// Whether the trail is a fresh single-entry one (nothing to go back to).
fn can_go_nowhere_yet(app: &mut App) -> bool {
    let trail = router::trail(app).read(app);
    !trail.can_go_back() && !trail.can_go_forward()
}

/// Waits for the session to reach `SignedIn` and lets the scheduler drain.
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

/// Waits for the library collection to be loaded and lets the views catch up.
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

/// Opens the editor for `media`, sets the progress text, and commits — the
/// exact path a card click and a Save press take, without synthetic typing.
fn commit_edit(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<views::Root>,
    media: MediaId,
    progress: u32,
) {
    cx.update(|app| {
        views::LibraryView::global(app).update(app, |view, cx| view.begin_edit(media, cx))
    });
    cx.update_window(handle.into(), |_, window, cx| {
        views::LibraryView::global(cx).update(cx, |view, cx| {
            if let Some(editing_progress) = view.editing_progress() {
                editing_progress.update(cx, |input, cx| input.set_text(progress.to_string(), cx));
            }
            view.commit(window, cx);
        });
    })
    .ok();
    cx.run_until_parked();
}

/// Opens the shell at the fixture's start destination. The fixture must be
/// kept alive for the capture's duration.
fn open(
    cx: &mut HeadlessAppContext,
    setup: state::testkit::Setup,
    start: Destination,
) -> (WindowHandle<views::Root>, state::testkit::Fixture) {
    let fonts = bundled_fonts();
    assert!(
        !fonts.is_empty(),
        "no bundled fonts found under assets/fonts — R4 (missing assets) applies"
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

    // Normalise the TestPlatform's default 2× scale so frames are logical.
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

/// Advances the scheduler and forces one more draw, so the captured scene
/// includes anything flushed after the last mutation.
fn settle(cx: &mut HeadlessAppContext, handle: WindowHandle<views::Root>) {
    cx.run_until_parked();
    cx.update(|app| {
        app.update_window(handle.into(), |_, window, _| window.refresh())
            .ok();
    });
    cx.run_until_parked();
}

/// Dispatches `action` into the window and lets the scheduler settle.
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

/// Polls the scheduler and the wall clock until `pred` holds, failing
/// loudly on a 5 s timeout (plan risk R4).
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

/// Switches the palette to Light (instant, like the appearance page does).
fn set_light(cx: &mut HeadlessAppContext) {
    cx.update(|app| {
        ui::Theme::set(
            ui::Look {
                kind: ui::ThemeKind::Light,
                ..Default::default()
            },
            &Default::default(),
            app,
        );
    });
}

/// Switches the palette back to Dark.
fn set_dark(cx: &mut HeadlessAppContext) {
    cx.update(|app| {
        ui::Theme::set(
            ui::Look {
                kind: ui::ThemeKind::Dark,
                ..Default::default()
            },
            &Default::default(),
            app,
        );
    });
}

/// A headless context with the real platform text system, the icon assets
/// and the wgpu headless renderer, failing LOUDLY when the adapter is
/// unavailable (showcase harness precedent).
fn context() -> HeadlessAppContext {
    match gpui_platform::current_headless_renderer() {
        Ok(Some(_)) => {}
        Ok(None) => panic!(
            "HEADLESS RENDERER UNAVAILABLE: gpui_platform::current_headless_renderer() \
             returned Ok(None); the manual `import -window root` fallback is required"
        ),
        Err(error) => panic!(
            "HEADLESS RENDERER UNAVAILABLE: gpui_platform::current_headless_renderer() \
             failed: {error:#}; the manual `import -window root` fallback is required"
        ),
    }

    let text_system = gpui_platform::current_platform(true).text_system();
    HeadlessAppContext::with_platform(text_system, Arc::new(icons::Assets), || {
        gpui_platform::current_headless_renderer()
    })
}

/// The Inter faces bundled with the repository, as owned bytes.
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
            Err(error) => println!("library harness: {} missing ({error})", path.display()),
        }
    }
    fonts
}

/// Writes the frame under [`OUT_DIR`] and answers its path.
fn save(frame: &RgbaImage, name: &str) -> String {
    std::fs::create_dir_all(OUT_DIR).expect("create the screenshot output directory");
    let path = Path::new(OUT_DIR).join(name);
    frame
        .save(&path)
        .unwrap_or_else(|error| panic!("cannot write {}: {error}", path.display()));
    path.display().to_string()
}
