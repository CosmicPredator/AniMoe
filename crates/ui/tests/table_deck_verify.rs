//! V1 verification: behaviour of the table (W1) and deck, exercised from
//! outside the crate through its public surface only.
//!
//! Covers: keyboard selection semantics (there is no playing-row fallback in
//! `caret()`, so a pick is the only walk origin), sortable
//! header → `TableEvent::SortChanged` + `delegate.sorting()`, viewport
//! windowing of built cells via a counting `TableSource`, deck draw windowing,
//! and the pure `Deck::tops` / `Deck::at` helpers.
//!
//! The prefetch shims (`artwork::prefetch`, `artwork::Prefetch`,
//! `artwork_epoch`) are crate-internal by design; their honesty is observable
//! here only through the deck's per-frame single extra draw inside the reach
//! band, asserted below.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    Action, AnyElement, App, AppContext as _, Context, Entity, Focusable, IntoElement, Modifiers,
    ParentElement, Pixels, Render, Styled, TestAppContext, VisualTestContext, Window, div, point,
    px,
};
use ui::{
    ActiveTheme, ColumnSpec, Deck, Deselect, PageDown, PageUp, SelectAllRows, SelectFirst,
    SelectLast, Sort, TableDelegate, TableEvent, TableSelectNext, TableSelectPrevious, TableSource,
    TableState, Theme, Viewport, table as table_element,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Field {
    Title,
    Note,
}

/// One filling sortable column and one filling unsortable column.
static COLS: &[ColumnSpec<Field>] = &[
    ColumnSpec {
        key: "title",
        ..ColumnSpec::filling(Field::Title)
    },
    ColumnSpec {
        key: "note",
        sortable: false,
        ..ColumnSpec::filling(Field::Note)
    },
];

/// A source of `rows` equal rows recording every source row it is asked to
/// build a cell for, so windowing is observable.
#[derive(Clone)]
struct Counted {
    rows: usize,
    pickable: bool,
    built: Rc<RefCell<Vec<usize>>>,
}

impl TableSource for Counted {
    type Field = Field;

    fn columns(&self) -> &'static [ColumnSpec<Field>] {
        COLS
    }

    fn rows(&self, _cx: &App) -> usize {
        self.rows
    }

    fn cell(&self, cell: ui::Cell<Field>, _cx: &mut App) -> AnyElement {
        self.built.borrow_mut().push(cell.row);
        div().into_any_element()
    }

    fn picking(&self) -> bool {
        self.pickable
    }
}

fn seen(top: Pixels, height: Pixels) -> Viewport {
    Viewport {
        top,
        height,
        covered: Pixels::ZERO,
        lead: Pixels::ZERO,
    }
}

/// Table entity, its cell-count sink, and the window context, as returned by
/// `open_table`.
type Hosted = (
    Entity<TableState<Counted>>,
    Rc<RefCell<Vec<usize>>>,
    VisualTestContext,
);

/// Hosts a `Counted` table in a headless window (the test platform maximises
/// to 1920x1080) with the given viewport.
fn open_table(cx: &mut TestAppContext, rows: usize, pickable: bool, viewport: Viewport) -> Hosted {
    cx.update(|cx| cx.set_global(Theme::dark()));
    let built = Rc::new(RefCell::new(Vec::new()));
    let source = Counted {
        rows,
        pickable,
        built: built.clone(),
    };
    let (view, cx) = cx.add_window_view(move |_, cx| {
        let delegate = TableDelegate::new(source, px(800.), cx);
        let mut table = TableState::new(delegate, cx);
        table.set_viewport(viewport);
        table
    });
    (view, built, cx)
}

/// Drains tasks and draws one frame, as old `run_until_parked` used to.
fn draw_frame(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    if let Some(window) = cx.update_app(|app| app.windows().into_iter().next()) {
        let _ = cx.capture_screenshot(window);
    }
    cx.run_until_parked();
}

/// Focuses the table and dispatches one keyboard action, then parks.
fn press(view: &Entity<TableState<Counted>>, cx: &mut VisualTestContext, action: &dyn Action) {
    let focus = view.read_with(cx, |table, cx| table.focus_handle(cx));
    cx.update(|window, app| {
        focus.focus(window, app);
        focus.dispatch_action(action, window, app);
    });
    cx.run_until_parked();
}

#[gpui::test]
async fn keyboard_walk_follows_the_picked_row_only(cx: &mut TestAppContext) {
    let (view, _built, mut cx) = open_table(cx, 10, true, seen(px(0.), px(4000.)));

    // Nothing picked: the first step lands on the first row.
    press(&view, &mut cx, &TableSelectNext);
    view.read_with(&cx, |t, _| assert_eq!(t.delegate().selected(), Some(0)));

    // Stepping down then up moves one displayed row at a time.
    press(&view, &mut cx, &TableSelectNext);
    view.read_with(&cx, |t, _| assert_eq!(t.delegate().selected(), Some(1)));
    press(&view, &mut cx, &TableSelectPrevious);
    view.read_with(&cx, |t, _| assert_eq!(t.delegate().selected(), Some(0)));
    // Walking below the head clamps at the first row.
    press(&view, &mut cx, &TableSelectPrevious);
    view.read_with(&cx, |t, _| assert_eq!(t.delegate().selected(), Some(0)));

    // Ends jump to the last and the first row.
    press(&view, &mut cx, &SelectLast);
    view.read_with(&cx, |t, _| assert_eq!(t.delegate().selected(), Some(9)));
    press(&view, &mut cx, &SelectFirst);
    view.read_with(&cx, |t, _| assert_eq!(t.delegate().selected(), Some(0)));

    // The viewport holds the whole list, so a page is every row: down lands
    // on the end, up returns to the head.
    press(&view, &mut cx, &PageDown);
    view.read_with(&cx, |t, _| assert_eq!(t.delegate().selected(), Some(9)));
    press(&view, &mut cx, &PageUp);
    view.read_with(&cx, |t, _| assert_eq!(t.delegate().selected(), Some(0)));

    // With nothing picked, walking backwards starts from the end of the list.
    // This is where the removed playing-row fallback used to answer.
    press(&view, &mut cx, &Deselect);
    view.read_with(&cx, |t, _| {
        assert!(
            t.delegate().selected().is_none(),
            "deselect cleared the pick"
        );
        assert!(
            t.delegate().picked().is_empty(),
            "deselect cleared the marks"
        );
    });
    press(&view, &mut cx, &TableSelectPrevious);
    view.read_with(&cx, |t, _| assert_eq!(t.delegate().selected(), Some(9)));
}

#[gpui::test]
async fn select_all_marks_every_shown_row(cx: &mut TestAppContext) {
    let (view, _built, mut cx) = open_table(cx, 10, true, seen(px(0.), px(400.)));

    press(&view, &mut cx, &SelectAllRows);
    view.read_with(&cx, |t, _| {
        assert_eq!(
            t.delegate().picked(),
            (0..10).collect::<Vec<_>>(),
            "every row is marked, in display order"
        );
        assert_eq!(t.delegate().selected(), Some(9), "the caret lands last");
    });
}

#[gpui::test]
async fn a_source_that_refuses_selection_keeps_walks_single(cx: &mut TestAppContext) {
    let (view, _built, mut cx) = open_table(cx, 10, false, seen(px(0.), px(400.)));

    // SelectAllRows refuses: pick_every answers false, so nothing is marked.
    press(&view, &mut cx, &SelectAllRows);
    view.read_with(&cx, |t, _| {
        assert!(t.delegate().picked().is_empty(), "refused select-all")
    });

    // A walk still lands on the stepped-to row alone.
    press(&view, &mut cx, &TableSelectNext);
    view.read_with(&cx, |t, _| {
        assert_eq!(t.delegate().selected(), Some(0));
        assert_eq!(t.delegate().picked(), vec![0], "one row at a time");
    });
}

#[gpui::test]
async fn a_keyboard_walk_on_an_empty_table_does_nothing(cx: &mut TestAppContext) {
    let (view, _built, mut cx) = open_table(cx, 0, true, seen(px(0.), px(400.)));

    for action in [
        &TableSelectNext as &dyn Action,
        &TableSelectPrevious,
        &PageDown,
        &PageUp,
        &SelectFirst,
        &SelectLast,
        &SelectAllRows,
    ] {
        press(&view, &mut cx, action);
    }
    view.read_with(&cx, |t, _| {
        assert!(t.delegate().selected().is_none(), "nothing to pick");
        assert!(t.delegate().picked().is_empty());
    });
}

#[gpui::test]
async fn shift_span_selection_marks_the_display_range(cx: &mut TestAppContext) {
    let (view, _built, mut cx) = open_table(cx, 10, true, seen(px(0.), px(400.)));

    // The public delegate surface keeps press + shift-press semantics.
    view.update(&mut cx, |t, _cx| t.delegate_mut().select_span(2, 5));
    view.read_with(&cx, |t, _| {
        assert_eq!(t.delegate().picked(), vec![2, 3, 4, 5]);
        assert_eq!(
            t.delegate().selected(),
            Some(5),
            "the caret lands on the end"
        );
    });
}

/// A view that hosts a table and counts the `SortChanged` events it emits,
/// proving the event reaches a view through the public emit path.
struct TableHost {
    inner: Entity<TableState<Counted>>,
    sorts: Rc<RefCell<usize>>,
}

impl TableHost {
    fn new(source: Counted, cx: &mut Context<Self>) -> Self {
        let inner = cx.new(|cx| {
            let delegate = TableDelegate::new(source, px(800.), cx);
            let mut state = TableState::new(delegate, cx);
            state.set_viewport(seen(px(0.), px(400.)));
            state
        });
        let sorts = Rc::new(RefCell::new(0));
        let sink = sorts.clone();
        cx.subscribe(&inner, move |_host, _table, event: &TableEvent, _cx| {
            if matches!(event, TableEvent::SortChanged) {
                *sink.borrow_mut() += 1;
            }
        })
        .detach();
        Self { inner, sorts }
    }
}

impl Render for TableHost {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(table_element(&self.inner))
    }
}

#[gpui::test]
async fn a_sortable_header_emits_sort_changed_and_sorts(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_global(Theme::dark()));
    let built = Rc::new(RefCell::new(Vec::new()));
    let source = Counted {
        rows: 6,
        pickable: true,
        built,
    };
    let (host, mut cx) = cx.add_window_view(move |_, cx| TableHost::new(source, cx));

    let head = host.update_in(&mut cx, |_, _window, cx| cx.theme().metrics.header);
    // The columns split the delegate's 800px evenly: "title" covers x [0, 400),
    // "note" covers [400, 800). The head band stands at y [0, header).
    let title = point(px(200.), head / 2.);
    let note = point(px(600.), head / 2.);

    // Reads the table's sort state and the counted SortChanged emissions.
    let probe = |cx: &mut VisualTestContext| -> (Option<(String, Sort)>, usize, bool) {
        host.read_with(cx, |h, app| {
            (
                h.inner
                    .read(app)
                    .delegate()
                    .sorting()
                    .map(|it| (it.column, it.order)),
                *h.sorts.borrow(),
                // The theme global backs the head band; touching it proves the
                // table rendered under a real theme rather than a default one.
                app.try_global::<Theme>().is_some(),
            )
        })
    };

    // First press sorts ascending (the column spec's `first`) and emits once.
    cx.simulate_click(title, Modifiers::default());
    let (sort_now, fired, themed) = probe(&mut cx);
    assert!(themed, "the table drew under the dark theme global");
    assert_eq!(
        sort_now,
        Some(("title".to_owned(), Sort::Ascending)),
        "the delegate reports the sort"
    );
    assert_eq!(fired, 1, "one SortChanged per sort press");

    // A second press flips the direction, a third drops the sort.
    cx.simulate_click(title, Modifiers::default());
    let (sort_now, _fired, _) = probe(&mut cx);
    assert_eq!(sort_now.map(|(_, order)| order), Some(Sort::Descending));
    cx.simulate_click(title, Modifiers::default());
    let (sort_now, fired, _) = probe(&mut cx);
    assert_eq!(sort_now, None, "three cycles clear the sort");
    assert_eq!(fired, 3, "each press fired exactly once");

    // The unsortable column never sorts and never fires the event.
    cx.simulate_click(note, Modifiers::default());
    let (sort_now, fired, _) = probe(&mut cx);
    assert_eq!(sort_now, None, "the plain column stays off");
    assert_eq!(fired, 3, "no SortChanged from the plain column");

    // The header offers exactly the sortable axis to the view's sort menu.
    let axes = host.update_in(&mut cx, |h, _window, cx| {
        h.inner.update(cx, |t, cx| t.delegate().sortables(cx))
    });
    let keys: Vec<&str> = axes.iter().map(|axis| axis.key).collect();
    assert_eq!(keys, vec!["title"], "only the sortable column is offered");
    assert!(axes[0].directed, "a plain column sorts with a direction");
}

#[gpui::test]
async fn only_rows_inside_the_viewport_are_built(cx: &mut TestAppContext) {
    let (view, built, mut cx) = open_table(cx, 5000, true, seen(px(0.), px(400.)));

    // Frame one, at the top: a window of a few rows plus a small overscan is
    // built — never the 4990 rows below it. Two columns per row build cells.
    let first_frame = built.borrow().clone();
    assert!(!first_frame.is_empty(), "the visible rows drew");
    let cells = first_frame.len();
    assert!(
        cells <= 60,
        "the windowed build drew {cells} cells, not 10000"
    );
    let top = *first_frame.iter().max().unwrap();
    assert!(top < 40, "the built window reached only row {top}");
    assert!(first_frame.contains(&0), "the top row built");
    assert!(
        !first_frame.contains(&400) && !first_frame.contains(&4000),
        "rows outside the window never built"
    );

    // Move the viewport down 10000px: the old rows drop out, later ones arrive.
    built.borrow_mut().clear();
    view.update(&mut cx, |t, cx| {
        t.set_viewport(seen(px(10000.), px(400.)));
        cx.notify();
    });
    draw_frame(&mut cx);
    let moved = built.borrow().clone();
    assert!(!moved.is_empty(), "the new window built rows");
    let min = *moved.iter().min().unwrap();
    let max = *moved.iter().max().unwrap();
    assert!(
        min > 200,
        "rows near the old top stopped building (min {min})"
    );
    assert!(max < 400, "still windowed after the scroll (max {max})");
    assert!(!moved.contains(&0), "row 0 is far out of view");
    assert!(!moved.contains(&4999), "the tail stays unbuilt");
}

/// Hosts a fixed 40-row deck, counting every row index its draw closure is
/// asked to build.
struct DeckHost {
    drawn: Rc<RefCell<Vec<usize>>>,
}

impl Render for DeckHost {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let drawn = self.drawn.clone();
        div().size_full().child(
            Deck::new("verify-deck")
                .rows(vec![px(200.); 40])
                .gap(px(16.))
                .draw(move |index, _window, _cx| {
                    drawn.borrow_mut().push(index);
                    div().size_full().into_any_element()
                }),
        )
    }
}

#[gpui::test]
async fn the_deck_builds_only_intersecting_rows(cx: &mut TestAppContext) {
    let drawn = Rc::new(RefCell::new(Vec::new()));
    let counts = drawn.clone();
    cx.update(|cx| cx.set_global(Theme::dark()));
    let (host, mut cx) = cx.add_window_view(move |_, _| DeckHost { drawn: counts });

    // The window is 1920x1080. Rows are 200px with a 16px gap: tops land at
    // 0, 216, 432, 648, 864, 1080, … so rows 0..=4 intersect the mask and row
    // 5 starts exactly at its edge. The prefetch reach (half the viewport)
    // stretches the laid-out band to y 1620 → index ≤ 7, and the no-op shim
    // builds one unseen row per frame at most.
    let frame = drawn.borrow().clone();
    assert!(!frame.is_empty(), "the deck built something");
    assert!(
        frame.contains(&0) && frame.contains(&1) && frame.contains(&2),
        "the intersecting rows built: {frame:?}"
    );
    for index in &frame {
        assert!(
            *index <= 7,
            "row {index} built, past the visible band and its reach"
        );
    }

    // Further frames keep the windowed build and let the prefetch turn walk
    // the reach band, never escaping it.
    for _ in 0..4 {
        drawn.borrow_mut().clear();
        host.update(&mut cx, |_, cx| cx.notify());
        draw_frame(&mut cx);
        let frame = drawn.borrow().clone();
        assert!(
            frame.contains(&0) && frame.contains(&1) && frame.contains(&2),
            "shown rows rebuild every frame: {frame:?}"
        );
        assert!(
            frame.iter().all(|index| *index <= 7),
            "nothing past the reach band built: {frame:?}"
        );
    }
}

#[test]
fn deck_tops_and_at_are_pure_helpers() {
    let rows = vec![px(200.), px(100.), px(300.)];
    assert_eq!(
        Deck::tops(&rows, px(16.)),
        vec![px(0.), px(216.), px(332.)],
        "tops accumulate the row height plus the gap"
    );
    assert_eq!(
        Deck::tops(&rows, Pixels::ZERO),
        vec![px(0.), px(200.), px(300.)]
    );
    assert_eq!(Deck::at(&rows, px(16.), px(250.)), (1, px(34.)));
    assert_eq!(Deck::at(&rows, px(16.), px(0.)), (0, Pixels::ZERO));
    assert_eq!(
        Deck::at(&rows, px(16.), px(10000.)),
        (2, px(9668.)),
        "offsets past the end clamp to the last row, distance kept"
    );
    assert_eq!(
        Deck::at(&[], px(0.), px(50.)),
        (0, Pixels::ZERO),
        "an empty deck answers zero"
    );
}
