//! Headless regression suite for the ported ui primitives, trimmed from Sonora's
//! `crates/ui/tests/a11y_tree.rs` (which keeps sonorahq/sonora#1101 fixed: NVDA heard silence).
//!
//! A node reaches the AccessKit tree only when its element carries BOTH an id
//! and a role (`Element::a11y_role()` returns `Some`). Each test renders one
//! primitive inside a headless window and snapshots the built element, which is
//! exactly what the frame builder inspects before pushing a node. Add a case
//! here with every new primitive so CI fails when a role or name goes missing.
//!
//! A full `TreeUpdate` dump is not possible here: `TestWindow::a11y_init` is a
//! no-op, so the active flag never flips and `debug_a11y_tree_json` stays
//! `None`. The `NO NODE` lines below are the silence: no role means no node,
//! so a screen reader falls back to announcing the whole window.
//!
//! Carried over from Sonora's header, and true of these ports unchanged:
//! `Switch`, `Kbd`, `Menu`, `Modal`, `Picker` and the `IconButton` wrapper
//! box their element into `AnyElement`/`Motion`/`Glowed` before returning, and
//! those do not forward `a11y_role` (verified in the pinned fork:
//! `impl Element for AnyElement` at gpui `crates/gpui/src/element.rs:756`
//! overrides no a11y method). The roles themselves ARE set on nested elements
//! (switch.rs:126 `Switch`, kbd.rs:128 `Label`, modal.rs:376 `Dialog`,
//! menu.rs:1341 `Menu`, menu.rs:1019 `MenuItem`), so the live tree still nests
//! them during prepaint; only a headless snapshot is blind to them. Their
//! cases below assert that documented top-level blindness as a canary, and the
//! live announcement stays a manual NVDA pass, exactly as in Sonora.
//!
//! Scrubber/Pin/OptionCard/OtpInput/DraggedPin/RangeScrubber/Spot cases are
//! dropped with their music-only sources (plan §2.4 "Deliberately NOT ported").

use std::{cell::RefCell, panic::AssertUnwindSafe, rc::Rc};

use gpui::{
    App, AppContext as _, Context, Element, InteractiveElement as _, IntoElement, Render,
    RenderOnce, StatefulInteractiveElement as _, TestAppContext, Window,
    accesskit::{Action, Node, Role},
    div,
};
use ui::{
    Button, Card, Checkbox, Field, Form, Glowing as _, Hint, IconButton, Input, Kbd, Label, Menu,
    MenuItem, Modal, Picker, Popovers, ProgressBar, Radio, Switch, Theme, Toast,
};

/// Formats what the frame builder would put in the tree for `element`.
/// Sonora's formatter plus the numeric bounds, which `ProgressBar` is required to carry.
fn snapshot(element_name: &str, element: &impl Element) -> String {
    let id = element.id().map(|id| format!("{id:?}"));
    match element.a11y_role() {
        None => format!("{element_name}: NO NODE (id={id:?}, role=None)"),
        Some(role) => {
            let mut node = Node::new(role);
            element.write_a11y_info(&mut node);
            // AccessKit names a label by its value on every platform and ignores its aria label.
            let name = match role {
                Role::Label => node.value(),
                _ => node.label(),
            };
            format!(
                "{element_name}: role={role:?} id={id:?} name={name:?} description={:?} click={} focus={} toggled={:?} value={:?} min={:?} max={:?} text={:?} placeholder={:?} selected={:?} expanded={:?} level={:?} step={}",
                node.description(),
                node.supports_action(Action::Click),
                node.supports_action(Action::Focus),
                node.toggled(),
                node.numeric_value(),
                node.min_numeric_value(),
                node.max_numeric_value(),
                node.value(),
                node.placeholder(),
                node.is_selected(),
                node.is_expanded(),
                node.level(),
                node.supports_action(Action::Increment) && node.supports_action(Action::Decrement),
            )
        }
    }
}

type Inspect = Box<dyn FnOnce(&mut Window, &mut App) -> String + 'static>;

/// Root view that builds one primitive, snapshots it, then draws nothing.
struct Probe {
    log: Rc<RefCell<Vec<String>>>,
    inspect: Option<Inspect>,
}

impl Render for Probe {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(inspect) = self.inspect.take() {
            self.log.borrow_mut().push(inspect(window, cx));
        }
        div().into_any_element()
    }
}

/// Opens a headless window whose root builds one primitive and returns the
/// snapshot lines it recorded.
fn open_probe(
    cx: &mut TestAppContext,
    inspect: impl FnOnce(&mut Window, &mut App) -> String + 'static,
) -> Vec<String> {
    cx.update(|cx| cx.set_global(Theme::dark()));
    let log = Rc::new(RefCell::new(Vec::new()));
    let probe_log = log.clone();
    let (_view, probe_cx) = cx.add_window_view(move |_, _| Probe {
        log: probe_log,
        inspect: Some(Box::new(inspect)),
    });
    probe_cx.run_until_parked();
    cx.run_until_parked();
    let lines = log.borrow().clone();
    for line in &lines {
        println!("{line}");
    }
    lines
}

fn rendered(lines: &[String], what: &str) -> Vec<String> {
    assert!(
        !lines.is_empty(),
        "{what}: probe view never rendered, no snapshot to assert on"
    );
    lines.to_vec()
}

// ---------------------------------------------------------------- Button (W3)

#[gpui::test]
async fn button_advertises_role_and_name(cx: &mut TestAppContext) {
    let lines = open_probe(cx, |window, cx| {
        let element = Button::new("play")
            .label("Play")
            .render(window, cx)
            .into_element();
        snapshot("button", &element)
    });
    let lines = rendered(&lines, "button");
    assert!(
        lines.iter().any(|line| line.contains("role=Button")),
        "button exposes no Role::Button, screen readers skip it: {lines:?}"
    );
    assert!(
        lines.iter().any(|line| line.contains("Play")),
        "button exposes no accessible name, screen readers announce nothing: {lines:?}"
    );
}

#[gpui::test]
async fn icon_only_button_names_itself_from_tooltip(cx: &mut TestAppContext) {
    let lines = open_probe(cx, |window, cx| {
        let element = Button::new("play")
            .icon("icons/play.svg")
            .tooltip("play")
            .render(window, cx)
            .into_element();
        snapshot("icon-button", &element)
    });
    let lines = rendered(&lines, "icon-button");
    assert!(
        lines.iter().any(|line| line.contains("role=Button")),
        "icon-only button exposes no Role::Button, screen readers skip it: {lines:?}"
    );
    assert!(
        lines.iter().any(|line| line.contains("name=Some")),
        "icon-only button exposes no accessible name for its tooltip: {lines:?}"
    );
}

#[gpui::test]
async fn named_button_reads_its_label_as_description(cx: &mut TestAppContext) {
    let lines = open_probe(cx, |window, cx| {
        let element = Button::new("language-picker")
            .label("English")
            .name("Language")
            .render(window, cx)
            .into_element();
        snapshot("named-button", &element)
    });
    let lines = rendered(&lines, "named-button");
    assert!(
        lines
            .iter()
            .any(|line| line.contains("name=Some(\"Language\")")),
        "named button is announced by its visible label instead of its name: {lines:?}"
    );
    assert!(
        lines
            .iter()
            .any(|line| line.contains("description=Some(\"English\")")),
        "named button drops its visible label, the current choice goes unheard: {lines:?}"
    );
}

#[gpui::test]
async fn tab_button_reads_as_a_selected_tab(cx: &mut TestAppContext) {
    let lines = open_probe(cx, |window, cx| {
        let element = Button::new("anime")
            .label("Anime")
            .tab()
            .selected(true)
            .render(window, cx)
            .into_element();
        snapshot("tab", &element)
    });
    let lines = rendered(&lines, "tab");
    assert!(
        lines.iter().any(|line| line.contains("role=Tab")),
        "tab button reads as a plain button, the tab list loses its shape: {lines:?}"
    );
    assert!(
        lines
            .iter()
            .any(|line| line.contains("selected=Some(true)")),
        "tab button does not say which tab is chosen: {lines:?}"
    );
}

#[gpui::test]
async fn button_advertises_expanded_and_toggled_state(cx: &mut TestAppContext) {
    let lines = open_probe(cx, |window, cx| {
        let element = Button::new("favourite")
            .label("Favourite")
            .toggled(true)
            .expanded(false)
            .render(window, cx)
            .into_element();
        snapshot("state-button", &element)
    });
    let lines = rendered(&lines, "state-button");
    assert!(
        lines.iter().any(|line| line.contains("toggled=Some(True)")),
        "toggle button does not say whether it is on: {lines:?}"
    );
    assert!(
        lines
            .iter()
            .any(|line| line.contains("expanded=Some(false)")),
        "menu button does not say whether its menu is open: {lines:?}"
    );
}

/// A button turned off with a reason announces it, so a screen reader hears why it cannot be
/// pressed the way a pointer reads it off the tooltip.
#[gpui::test]
async fn disabled_button_reads_its_reason_as_description(cx: &mut TestAppContext) {
    let lines = open_probe(cx, |window, cx| {
        let element = Button::new("sync-now")
            .icon("icons/refresh.svg")
            .tooltip("sync-now")
            .disabled(true)
            .reason("Waiting until the session moves on")
            .render(window, cx)
            .into_element();
        snapshot("held-button", &element)
    });
    let lines = rendered(&lines, "held-button");
    assert!(
        lines
            .iter()
            .any(|line| line.contains("description=Some(\"Waiting until the session moves on\")")),
        "a button turned off drops its reason, so why it is off goes unheard: {lines:?}"
    );
}

// ---------------------------------------------------------- IconButton (W3, new)

/// R15: `IconButton` must not reach the screen reader silent. Button's
/// `debug_assert!` (button.rs:826) is the guard, and it has to fire through the
/// wrapper too: an unnamed icon button is unwearable, so rendering one panics in
/// dev. This is the same element IconButton forwards to
/// (`Button::new(id).ghost().icon(icon)`, icon_button.rs:21).
#[gpui::test]
async fn icon_button_without_a_name_panics(cx: &mut TestAppContext) {
    let outcome = std::panic::catch_unwind(AssertUnwindSafe(|| {
        open_probe(cx, |window, cx| {
            let element = IconButton::new("close", "icons/close.svg")
                .render(window, cx)
                .into_element();
            snapshot("nameless-icon-button", &element)
        });
    }));
    let message = match outcome {
        Err(panic) => panic
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| panic.downcast_ref::<&str>().map(|s| (*s).to_owned()))
            .unwrap_or_default(),
        Ok(lines) => {
            panic!("IconButton without name or tooltip rendered without a panic: {lines:?}")
        }
    };
    assert!(
        message.contains("button without label or tooltip"),
        "IconButton did not trip Button's a11y debug_assert, it failed for another reason: {message}"
    );
}

/// The wrapper is thin: the named button it forwards to carries role and name at
/// the top level, so the live tree announces an IconButton exactly as a Button.
#[gpui::test]
async fn named_icon_button_forwards_to_a_spoken_button(cx: &mut TestAppContext) {
    let lines = open_probe(cx, |window, cx| {
        let element = Button::new("close")
            .ghost()
            .icon("icons/close.svg")
            .tooltip("common-close")
            .render(window, cx)
            .into_element();
        snapshot("equivalent-icon-button", &element)
    });
    let lines = rendered(&lines, "equivalent-icon-button");
    assert!(
        lines
            .iter()
            .any(|line| line.contains("role=Button") && line.contains("name=Some")),
        "the button shape IconButton builds is not announced as a named button: {lines:?}"
    );
}

/// Canary for the wrapper's erasure: `IconButton::render` returns
/// `self.button.render(..).into_any_element()` (icon_button.rs:149) and
/// `AnyElement` does not forward `a11y_role` at the pinned rev, so the built
/// output reads NO NODE even though the live tree still nests the inner button
/// node (the Switch situation Sonora documents in its header). If the wrapper
/// is ever unboxed the snapshot gains `role=Button` and this test fails loudly
/// in the right direction: update it to assert the role then.
#[gpui::test]
async fn icon_button_role_sits_inside_its_wrapper(cx: &mut TestAppContext) {
    let lines = open_probe(cx, |window, cx| {
        let element = IconButton::new("close", "icons/close.svg")
            .tooltip("common-close")
            .render(window, cx)
            .into_element();
        snapshot("icon-button", &element)
    });
    let lines = rendered(&lines, "icon-button");
    assert!(
        lines.iter().all(|line| line.contains("NO NODE")),
        "IconButton's built output started showing a role: AnyElement forwarding changed, tighten this case to assert role=Button: {lines:?}"
    );
}

// ---------------------------------------------------------- ProgressBar (W3, new)

#[gpui::test]
async fn progress_bar_advertises_value_and_bounds(cx: &mut TestAppContext) {
    let lines = open_probe(cx, |window, cx| {
        let element = ProgressBar::new("episode-progress", 0.35)
            .name("Watching")
            .render(window, cx)
            .into_element();
        snapshot("progress", &element)
    });
    let lines = rendered(&lines, "progress");
    assert!(
        lines
            .iter()
            .any(|line| line.contains("role=ProgressIndicator")),
        "progress bar exposes no Role::ProgressIndicator, screen readers skip it: {lines:?}"
    );
    assert!(
        lines
            .iter()
            .any(|line| line.contains("name=Some(\"Watching\")")),
        "progress bar drops its name: {lines:?}"
    );
    assert!(
        lines.iter().any(|line| line.contains("value=Some(35.0)")),
        "progress bar exposes no aria numeric value at 100-point scale: {lines:?}"
    );
    assert!(
        lines
            .iter()
            .any(|line| line.contains("min=Some(0.0)") && line.contains("max=Some(100.0)")),
        "progress bar does not announce its range: {lines:?}"
    );
}

#[gpui::test]
async fn progress_bar_clamps_values_into_the_bar(cx: &mut TestAppContext) {
    let lines = open_probe(cx, |window, cx| {
        let over = ProgressBar::new("over", 1.4)
            .render(window, cx)
            .into_element();
        let under = ProgressBar::new("under", -0.2)
            .render(window, cx)
            .into_element();
        let mut over_node = Node::new(Role::ProgressIndicator);
        over.write_a11y_info(&mut over_node);
        let mut under_node = Node::new(Role::ProgressIndicator);
        under.write_a11y_info(&mut under_node);
        format!(
            "over={} under={}",
            over_node.numeric_value().unwrap_or(f64::NAN),
            under_node.numeric_value().unwrap_or(f64::NAN),
        )
    });
    let lines = rendered(&lines, "progress clamp");
    assert!(
        lines.iter().any(|line| line.contains("over=100")),
        "a value above the whole escapes the bar: {lines:?}"
    );
    assert!(
        lines.iter().any(|line| line.contains("under=0")),
        "a value below nothing escapes the bar: {lines:?}"
    );
}

// -------------------------------------------------- wrapped-role canaries (W3/W4)

/// Sonora's own limitation, inherited unchanged: `Switch` sets `Role::Switch`
/// with its toggled state on the inner track div (switch.rs:126-128) and boxes
/// the result into `AnyElement`/`Motion` wrappers, so only the live tree nests
/// the node. The headless built output must read NO NODE — and if that ever
/// flips, assert the role here.
#[gpui::test]
async fn switch_role_sits_inside_its_wrapper(cx: &mut TestAppContext) {
    let lines = open_probe(cx, |window, cx| {
        let element = Switch::new("airplane-mode", true)
            .name("Airplane mode")
            .render(window, cx)
            .into_element();
        snapshot("switch", &element)
    });
    let lines = rendered(&lines, "switch");
    assert!(
        lines.iter().all(|line| line.contains("NO NODE")),
        "Switch's built output started showing a role: forwarding changed, tighten this case to assert role=Switch with a name: {lines:?}"
    );
}

/// Same for `Kbd`: `spoken` puts `Role::Label` with the spelled value on the
/// key row (kbd.rs:127-131), boxed below the returned `AnyElement`.
#[gpui::test]
async fn kbd_role_sits_inside_its_wrapper(cx: &mut TestAppContext) {
    let lines = open_probe(cx, |window, cx| {
        let element = Kbd::new("ctrl+k")
            .spoken("filter-focus")
            .render(window, cx)
            .into_element();
        snapshot("kbd", &element)
    });
    let lines = rendered(&lines, "kbd");
    assert!(
        lines.iter().all(|line| line.contains("NO NODE")),
        "Kbd's built output started showing a role: forwarding changed, tighten this case to assert role=Label with its spelled value: {lines:?}"
    );
}

// --------------------------------------------------------- wrapped primitives (W3)

#[gpui::test]
async fn hint_reads_as_image_named_by_its_words(cx: &mut TestAppContext) {
    let lines = open_probe(cx, |window, cx| {
        let element = Hint::new("advanced", "For self-hosted accounts")
            .render(window, cx)
            .into_element();
        snapshot("hint", &element)
    });
    let lines = rendered(&lines, "hint");
    assert!(
        lines.iter().any(|line| line.contains("role=Image")),
        "hint exposes no Role::Image, screen readers skip it: {lines:?}"
    );
    assert!(
        lines
            .iter()
            .any(|line| line.contains("name=Some(\"For self-hosted accounts\")")),
        "hint is not named by its words, screen readers announce nothing: {lines:?}"
    );
}

#[gpui::test]
async fn checkbox_advertises_role_and_state(cx: &mut TestAppContext) {
    let lines = open_probe(cx, |window, cx| {
        let element = Checkbox::new("adult", true)
            .label("Show adult content")
            .render(window, cx)
            .into_element();
        snapshot("checkbox", &element)
    });
    let lines = rendered(&lines, "checkbox");
    assert!(
        lines.iter().any(|line| line.contains("role=CheckBox")),
        "checkbox exposes no Role::CheckBox, screen readers skip it: {lines:?}"
    );
    assert!(
        lines.iter().any(|line| line.contains("toggled=Some")),
        "checkbox exposes no toggled state, screen readers cannot announce on/off: {lines:?}"
    );
}

#[gpui::test]
async fn checkbox_takes_a_name_without_a_label(cx: &mut TestAppContext) {
    let lines = open_probe(cx, |window, cx| {
        let element = Checkbox::new("consent", false)
            .name("Share usage")
            .render(window, cx)
            .into_element();
        snapshot("named-checkbox", &element)
    });
    let lines = rendered(&lines, "named-checkbox");
    assert!(
        lines
            .iter()
            .any(|line| line.contains("name=Some(\"Share usage\")")),
        "checkbox without a label is announced as nothing but its state: {lines:?}"
    );
}

#[gpui::test]
async fn silent_checkbox_stays_out_of_the_tree(cx: &mut TestAppContext) {
    let lines = open_probe(cx, |window, cx| {
        let element = Checkbox::new("library-mark", true)
            .silent()
            .render(window, cx)
            .into_element();
        snapshot("silent-checkbox", &element)
    });
    let lines = rendered(&lines, "silent-checkbox");
    assert!(
        lines.iter().all(|line| line.contains("NO NODE")),
        "a silent checkbox still adds a nameless checkbox beside the row that names it: {lines:?}"
    );
}

#[gpui::test]
async fn radio_advertises_role_and_state(cx: &mut TestAppContext) {
    let lines = open_probe(cx, |window, cx| {
        let element = Radio::new("quality", true)
            .render(window, cx)
            .into_element();
        snapshot("radio", &element)
    });
    let lines = rendered(&lines, "radio");
    assert!(
        lines.iter().any(|line| line.contains("role=RadioButton")),
        "radio exposes no Role::RadioButton, screen readers skip it: {lines:?}"
    );
    assert!(
        lines.iter().any(|line| line.contains("toggled=Some")),
        "radio exposes no toggled state, screen readers cannot announce on/off: {lines:?}"
    );
}

#[gpui::test]
async fn radio_names_the_option_it_marks(cx: &mut TestAppContext) {
    let lines = open_probe(cx, |window, cx| {
        let element = Radio::new("quality-high", true)
            .name("High")
            .render(window, cx)
            .into_element();
        snapshot("named-radio", &element)
    });
    let lines = rendered(&lines, "named-radio");
    assert!(
        lines
            .iter()
            .any(|line| line.contains("name=Some(\"High\")")),
        "radio mark is announced as nothing but its state: {lines:?}"
    );
}

#[gpui::test]
async fn silent_radio_stays_out_of_the_tree(cx: &mut TestAppContext) {
    let lines = open_probe(cx, |window, cx| {
        let element = Radio::new("provider-radio", true)
            .silent()
            .render(window, cx)
            .into_element();
        snapshot("silent-radio", &element)
    });
    let lines = rendered(&lines, "silent-radio");
    assert!(
        lines.iter().all(|line| line.contains("NO NODE")),
        "a silent radio still adds a nameless radio button beside the row that names it: {lines:?}"
    );
}

// ----------------------------------------------------------------- Input (W3)

#[gpui::test]
async fn input_names_itself_from_hint(cx: &mut TestAppContext) {
    let lines = open_probe(cx, |window, cx| {
        let field = cx.new(|cx| Input::new("common-search", cx));
        field.update(cx, |field, cx| {
            snapshot("input", &field.render(window, cx).into_element())
        })
    });
    let lines = rendered(&lines, "input");
    assert!(
        lines.iter().any(|line| line.contains("role=TextInput")),
        "input exposes no Role::TextInput, screen readers skip it: {lines:?}"
    );
    assert!(
        lines.iter().any(|line| line.contains("name=Some")),
        "input exposes no accessible name for its hint, screen readers announce nothing: {lines:?}"
    );
}

#[gpui::test]
async fn masked_input_reads_as_a_password_field(cx: &mut TestAppContext) {
    let lines = open_probe(cx, |window, cx| {
        let field = cx.new(|cx| Input::new("common-search", cx).masked());
        field.update(cx, |field, cx| {
            snapshot("masked-input", &field.render(window, cx).into_element())
        })
    });
    let lines = rendered(&lines, "masked-input");
    assert!(
        lines.iter().any(|line| line.contains("role=PasswordInput")),
        "masked input does not say it hides what is typed: {lines:?}"
    );
}

#[gpui::test]
async fn named_input_reads_its_hint_as_placeholder(cx: &mut TestAppContext) {
    let lines = open_probe(cx, |window, cx| {
        let field = cx.new(|cx| Input::new("common-search", cx).name("common-save"));
        field.update(cx, |field, cx| {
            snapshot("named-input", &field.render(window, cx).into_element())
        })
    });
    let lines = rendered(&lines, "named-input");
    assert!(
        lines.iter().any(|line| line.contains("placeholder=Some")),
        "named input drops its hint: {lines:?}"
    );
    assert!(
        !lines.iter().any(|line| line.contains("name=None")),
        "named input exposes no accessible name: {lines:?}"
    );
}

// ---------------------------------------------------------------- Label (W3)

#[gpui::test]
async fn spoken_text_names_itself_from_its_value(cx: &mut TestAppContext) {
    let lines = open_probe(cx, |window, cx| {
        let element = Label::new("0.45.0")
            .spoken("version")
            .render(window, cx)
            .into_element();
        snapshot("spoken", &element)
    });
    let lines = rendered(&lines, "spoken");
    assert!(
        lines.iter().any(|line| line.contains("role=Label")),
        "spoken text exposes no Role::Label, screen readers skip it: {lines:?}"
    );
    assert!(
        lines
            .iter()
            .any(|line| line.contains("name=Some(\"0.45.0\")")),
        "spoken text has no value, a label without one is announced as nothing: {lines:?}"
    );
}

#[gpui::test]
async fn steady_text_speaks_only_its_value(cx: &mut TestAppContext) {
    let lines = open_probe(cx, |window, cx| {
        let element = Label::new("EP 12")
            .steady(["EP 1".into(), "EP 120".into()])
            .spoken("episode")
            .render(window, cx)
            .into_element();
        snapshot("spoken-steady", &element)
    });
    let lines = rendered(&lines, "spoken-steady");
    assert!(
        lines
            .iter()
            .any(|line| line.contains("role=Label") && line.contains("name=Some(\"EP 12\")")),
        "steady text is not announced by its value: {lines:?}"
    );
    assert!(
        !lines.iter().any(|line| line.contains("EP 120")),
        "steady text announces the widths it only measures: {lines:?}"
    );
}

#[gpui::test]
async fn said_text_speaks_in_place_of_what_it_shows(cx: &mut TestAppContext) {
    let lines = open_probe(cx, |window, cx| {
        let element = Label::new("-3:21")
            .spoken("left")
            .said("3 minutes 21 seconds left")
            .render(window, cx)
            .into_element();
        snapshot("spoken-said", &element)
    });
    let lines = rendered(&lines, "spoken-said");
    assert!(
        lines
            .iter()
            .any(|line| line.contains("name=Some(\"3 minutes 21 seconds left\")")),
        "said text is not what screen readers hear: {lines:?}"
    );
}

#[gpui::test]
async fn spoken_heading_lists_among_headings(cx: &mut TestAppContext) {
    let lines = open_probe(cx, |window, cx| {
        let element = Label::new("About")
            .title()
            .heading("about", 2)
            .render(window, cx)
            .into_element();
        snapshot("spoken-heading", &element)
    });
    let lines = rendered(&lines, "spoken-heading");
    assert!(
        lines.iter().any(|line| line.contains("role=Heading")),
        "spoken heading exposes no Role::Heading: {lines:?}"
    );
    assert!(
        lines
            .iter()
            .any(|line| line.contains("name=Some(\"About\")")),
        "spoken heading exposes no accessible name: {lines:?}"
    );
    assert!(
        lines.iter().any(|line| line.contains("level=Some(2)")),
        "spoken heading has no level: {lines:?}"
    );
}

#[gpui::test]
async fn spoken_eyebrow_reads_as_written(cx: &mut TestAppContext) {
    let lines = open_probe(cx, |window, cx| {
        let element = Label::new("Planning")
            .eyebrow()
            .spoken("planning")
            .render(window, cx)
            .into_element();
        snapshot("spoken-eyebrow", &element)
    });
    let lines = rendered(&lines, "spoken-eyebrow");
    assert!(
        lines
            .iter()
            .any(|line| line.contains("name=Some(\"Planning\")")),
        "spoken eyebrow is read in capitals or not at all: {lines:?}"
    );
}

#[gpui::test]
async fn spoken_vacant_names_itself_from_its_value(cx: &mut TestAppContext) {
    let lines = open_probe(cx, |window, cx| {
        let element = Label::new("Nothing here yet")
            .vacant()
            .spoken("empty")
            .render(window, cx)
            .into_element();
        snapshot("spoken-vacant", &element)
    });
    let lines = rendered(&lines, "spoken-vacant");
    assert!(
        lines
            .iter()
            .any(|line| line.contains("name=Some(\"Nothing here yet\")")),
        "spoken vacancy is announced as nothing: {lines:?}"
    );
}

#[gpui::test]
async fn status_vacant_announces_itself(cx: &mut TestAppContext) {
    let lines = open_probe(cx, |window, cx| {
        let element = Label::new("No matches")
            .vacant()
            .status("no-matches")
            .render(window, cx)
            .into_element();
        snapshot("status-vacant", &element)
    });
    let lines = rendered(&lines, "status-vacant");
    assert!(
        lines.iter().any(|line| line.contains("role=Status")),
        "status vacancy exposes no Role::Status, screen readers miss it: {lines:?}"
    );
    assert!(
        lines
            .iter()
            .any(|line| line.contains("name=Some(\"No matches\")")),
        "status vacancy is announced as nothing: {lines:?}"
    );
}

// ---------------------------------------------------------------- Toast (W4)

#[gpui::test]
async fn toast_announces_status_with_message(cx: &mut TestAppContext) {
    let lines = open_probe(cx, |window, cx| {
        let element = Toast::new("saved", "Entry updated")
            .render(window, cx)
            .into_element();
        snapshot("toast", &element)
    });
    let lines = rendered(&lines, "toast");
    assert!(
        lines.iter().any(|line| line.contains("role=Status")),
        "toast exposes no Role::Status, screen readers skip it: {lines:?}"
    );
    assert!(
        lines.iter().any(|line| line.contains("Entry updated")),
        "toast exposes no accessible name for its message, screen readers announce nothing: {lines:?}"
    );
}

// ----------------------------------------------------------------- Form (W4)

#[gpui::test]
async fn form_reads_as_a_named_form(cx: &mut TestAppContext) {
    let lines = open_probe(cx, |window, cx| {
        let field = cx.new(|cx| Input::new("common-search", cx));
        let element = Form::new("sign-in")
            .name("Sign in")
            .field(Field::new(&field, cx))
            .render(window, cx)
            .into_element();
        snapshot("form", &element)
    });
    let lines = rendered(&lines, "form");
    assert!(
        lines.iter().any(|line| line.contains("role=Form")),
        "form exposes no Role::Form, screen readers cannot tell its fields belong together: {lines:?}"
    );
    assert!(
        lines.iter().any(|line| line.contains("Sign in")),
        "form exposes no accessible name: {lines:?}"
    );
}

#[gpui::test]
async fn labelled_field_reads_as_a_group_named_for_its_label(cx: &mut TestAppContext) {
    let lines = open_probe(cx, |window, cx| {
        let control = cx.new(|cx| Input::new("common-search", cx));
        let element = Field::new(&control, cx)
            .label("Server address")
            .render(window, cx)
            .into_element();
        snapshot("field", &element)
    });
    let lines = rendered(&lines, "field");
    assert!(
        lines.iter().any(|line| line.contains("role=Group")),
        "labelled field exposes no Role::Group, its label never reaches screen readers: {lines:?}"
    );
    assert!(
        lines.iter().any(|line| line.contains("Server address")),
        "labelled field is not named for its label: {lines:?}"
    );
}

#[gpui::test]
async fn required_field_says_so_beside_its_label(cx: &mut TestAppContext) {
    let lines = open_probe(cx, |window, cx| {
        let control = cx.new(|cx| Input::new("common-search", cx));
        let element = Field::new(&control, cx)
            .label("Server address")
            .required(true)
            .render(window, cx)
            .into_element();
        snapshot("required", &element)
    });
    let lines = rendered(&lines, "required");
    assert!(
        lines
            .iter()
            .any(|line| line.contains("name=Some(\"Server address\")")
                && line.contains("description=Some(\"Required\")")),
        "required field never tells screen readers it is required: {lines:?}"
    );
}

// ----------------------------------------------------------------- Card (W5, in scope here)

#[gpui::test]
async fn card_reads_its_description_and_choice(cx: &mut TestAppContext) {
    let lines = open_probe(cx, |window, cx| {
        let element = Card::new("anime", "Frieren")
            .description("Slice of life")
            .chosen(true)
            .press(|_, _, _| {})
            .render(window, cx)
            .into_element();
        snapshot("card", &element)
    });
    let lines = rendered(&lines, "card");
    assert!(
        lines
            .iter()
            .any(|line| line.contains("name=Some(\"Frieren\")")),
        "card exposes no accessible name for its title: {lines:?}"
    );
    assert!(
        lines
            .iter()
            .any(|line| line.contains("description=Some(\"Slice of life\")")),
        "card drops what its meta line says: {lines:?}"
    );
    assert!(
        lines
            .iter()
            .any(|line| line.contains("selected=Some(true)")),
        "card does not say it is the chosen one: {lines:?}"
    );
}

// ------------------------------------------------------- motion wrapper (W2, used by W4)

#[gpui::test]
async fn glowed_row_keeps_its_role_and_name(cx: &mut TestAppContext) {
    let lines = open_probe(cx, |window, cx| {
        let fill = cx.global::<Theme>().secondary_hover;
        let element = div()
            .id("member")
            .role(Role::ListItem)
            .aria_label("Ada")
            .glowed(fill)
            .render(window, cx)
            .into_element();
        snapshot("glowed-row", &element)
    });
    let lines = rendered(&lines, "glowed-row");
    assert!(
        lines.iter().any(|line| line.contains("role=ListItem")),
        "a row that fades its hover drops out of the tree: {lines:?}"
    );
    assert!(
        lines.iter().any(|line| line.contains("name=Some(\"Ada\")")),
        "a row that fades its hover loses its name: {lines:?}"
    );
}

// ------------------------------------------------------------- surface canaries (W4)

/// Canary for Sonora's documented headless limit, unchanged in the port: the
/// dialog's `Role::Dialog` with its title as name sits on the panel node
/// nested under the modal frame (modal.rs:374-378), and `Modal::render` returns
/// the frame boxed through `deferred`/`AnyElement`, so the built top-level
/// output reads NO NODE. The live tree still nests the panel node during
/// prepaint; its announcement is a manual NVDA pass, exactly as in Sonora.
#[gpui::test]
async fn modal_dialog_role_sits_on_its_nested_panel(cx: &mut TestAppContext) {
    let lines = open_probe(cx, |window, cx| {
        let element = Modal::new("delete-entry", "Delete entry?")
            .detail("It leaves your list.")
            .action(
                Button::new("confirm")
                    .label("Delete")
                    .on_click(|_, _, _| {}),
            )
            .render(window, cx)
            .into_element();
        snapshot("modal", &element)
    });
    let lines = rendered(&lines, "modal");
    assert!(
        lines.iter().all(|line| line.contains("NO NODE")),
        "Modal's built output started showing a role: forwarding changed, tighten this case to assert role=Dialog named for its title: {lines:?}"
    );
}

/// Same shape for menus: `Role::Menu` with the menu's name sits on the panel
/// (menu.rs:1340-1342) and rows carry `Role::MenuItem` (menu.rs:1019-1020),
/// both nested under the boxed surface `Menu::render` returns
/// (menu.rs:1451-1455).
#[gpui::test]
async fn menu_roles_sit_on_its_nested_panel(cx: &mut TestAppContext) {
    let lines = open_probe(cx, |window, cx| {
        let element = Menu::new("context")
            .name("Entry actions")
            .item(MenuItem::new("favourite", "Favourite").on_click(|_, _, _| {}))
            .render(window, cx)
            .into_element();
        snapshot("menu", &element)
    });
    let lines = rendered(&lines, "menu");
    assert!(
        lines.iter().all(|line| line.contains("NO NODE")),
        "Menu's built output started showing a role: forwarding changed, tighten this case to assert role=Menu named for its title: {lines:?}"
    );
}

/// And for the picker: its a11y contributions are the named trigger `Button`
/// (built by `Picker::render`, picker.rs:266-288) and the menu the popover
/// shows, both nested. The trigger is a Button with a label, so Button's own
/// case above is its announcement contract; here only the wrapper shape is
/// pinned.
#[gpui::test]
async fn picker_composes_spoken_parts(cx: &mut TestAppContext) {
    let lines = open_probe(cx, |window, cx| {
        let group = Popovers::default();
        let element = Picker::new("sort", &group, "Score")
            .render(window, cx)
            .into_element();
        snapshot("picker", &element)
    });
    let lines = rendered(&lines, "picker");
    assert!(
        lines.iter().all(|line| line.contains("NO NODE")),
        "Picker's built output started showing a role: forwarding changed, tighten this case to assert its trigger is a named button: {lines:?}"
    );
}

/// Keeps the linter honest that every snapshot goes through one formatter.
#[test]
fn snapshot_marks_missing_role_as_no_node() {
    let element = div().into_element();
    assert!(snapshot("plain-div", &element).contains("NO NODE"));
}
