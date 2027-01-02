//! The window's root: the shell the title bar, the workspace, the toasts and the demo dialog
//! hang from, and the one place the router's moves are turned into screens. The session decides
//! what a destination shows: signed out, the sign-in gate catches every page but the showcase;
//! signed in, unfinished destinations show the honest placeholder.

use std::rc::Rc;

use gpui::accesskit::Role;
use gpui::prelude::*;
use gpui::{
    AnyView, App, ClickEvent, Context, Entity, FocusHandle, Focusable, MouseButton,
    NavigationDirection, Render, StyleRefinement, Task, Window, deferred, div,
};
use input::{
    CloseWindow, DecreaseFontSize, IncreaseFontSize, MinimizeWindow, NavigateBack, NavigateForward,
    OpenActivity, OpenHome, OpenNotifications, OpenSearch, OpenSettings, OpenShowcase, Quit,
    ResetFontSize, ToggleSidebar, ToggleWindowFullscreen, WORKSPACE_CONTEXT, ZoomWindow,
};
use router::{Destination, Navigation, NavigationEvent};
use state::{FontStore, Session, SessionEvent, SessionState, Tracker, TrackerEvent};
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
use ui::WindowFrame;
use ui::motion::Stillness;
use ui::{
    ActiveTheme as _, Checkbox, Input, Modal, ModalFocus, ThemeKind, WindowBlur, backdrop, lingers,
};

use crate::chrome::toasts::ToastRequest;
use crate::chrome::{TitleBar, TitleBarOptions, ToastStack, window_radius};
use crate::screens::character::CharacterView;
use crate::screens::explore::ExploreView;
use crate::screens::home::HomeView;
use crate::screens::library::LibraryView;
use crate::screens::media::MediaView;
use crate::screens::placeholder::PlaceholderView;
use crate::screens::profile::ProfileView;
use crate::screens::review::ReviewView;
use crate::screens::search::SearchView;
use crate::screens::settings::SettingsView;
use crate::screens::showcase::ShowcaseView;
use crate::screens::sign_in::SignInView;
use crate::screens::staff::StaffView;
use crate::shared::appearance::Appearance;
use crate::shells::{Workspace, shell_context};

/// One step of the text size, which the font-size shortcuts walk the appearance's size by.
const FONT_STEP: f32 = ui::SCALE_STEP;

/// The dialog opener the showcase takes, kept as a named type for the closure's signature.
type Opener = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// Every screen the shell holds, created once and reused. Later groups drop
/// their views and their state entities into the same holder.
struct Screens {
    home: Entity<HomeView>,
    sign_in: Entity<SignInView>,
    showcase: Entity<ShowcaseView>,
    placeholder: Entity<PlaceholderView>,
    explore: Entity<ExploreView>,
    library: Entity<LibraryView>,
    media: Entity<MediaView>,
    review: Entity<ReviewView>,
    settings: Entity<SettingsView>,
    profile: Entity<ProfileView>,
    character: Entity<CharacterView>,
    staff: Entity<StaffView>,
    search: Entity<SearchView>,
}

/// Which screen the shell shows for a destination, resolved from the session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    /// The signed-in dashboard.
    Home,
    /// The sign-in gate, or the account view once signed in.
    SignIn,
    /// The design showcase: a dev shortcut's page, unlisted.
    Showcase,
    /// The Explore screen: the browse shelves of the destination's kind.
    Explore,
    /// The library: the anime or manga collection, per the destination's kind.
    Library,
    /// A media details page: one anime or manga by its AniList id.
    Media,
    /// A review page: one user review by its AniList id.
    Review,
    /// The Settings screen: the section rail over the seven panes.
    Settings,
    /// A user's profile page: the signed-in user for "me", a user by name.
    Profile,
    /// A character page: one character by its AniList id.
    Character,
    /// A staff page: one staff member by its AniList id.
    Staff,
    /// The search results: the query the title bar's field handed over.
    Search,
    /// An honest "lands in a later phase" page.
    Placeholder,
}

/// The view a destination shows. Signed out, every destination but the
/// showcase falls back to the gate, so no page the account cannot use is ever
/// reached. Signed in, the gate answers only for `SignIn` itself, either
/// Discover shows the Explore screen, either library shows the Library
/// screen, and the rest show the placeholder.
fn target(destination: &Destination, signed_in: bool) -> Target {
    match destination {
        Destination::Showcase => Target::Showcase,
        Destination::SignIn => Target::SignIn,
        Destination::Home if signed_in => Target::Home,
        Destination::Discover(_) if signed_in => Target::Explore,
        Destination::Library(_, _) | Destination::LibraryCustom(..) if signed_in => Target::Library,
        Destination::Media(..) if signed_in => Target::Media,
        Destination::Review(..) if signed_in => Target::Review,
        Destination::Character(_) if signed_in => Target::Character,
        Destination::Staff(_) if signed_in => Target::Staff,
        Destination::Profile(_) if signed_in => Target::Profile,
        Destination::Settings(_) if signed_in => Target::Settings,
        Destination::Search if signed_in => Target::Search,
        _ if !signed_in => Target::SignIn,
        _ => Target::Placeholder,
    }
}

/// Which surface a fresh frame hands the keyboard to.
enum Focus {
    /// The home screen's own focus handle.
    Home,
    /// The sign-in view's own focus handle.
    Gate,
    /// The Explore screen's own focus handle.
    Explore,
    /// The library screen's own focus handle.
    Library,
    /// The media details screen's own focus handle.
    Media,
    /// The review screen's own focus handle.
    Review,
    /// The profile screen's own focus handle.
    Profile,
    /// The character screen's own focus handle.
    Character,
    /// The staff screen's own focus handle.
    Staff,
    /// The workspace, the shell's fallback focus.
    Workspace,
}

pub struct Root {
    workspace: Entity<Workspace>,
    title_bar: Entity<TitleBar>,
    trail: Entity<Navigation>,
    appearance: Entity<Appearance>,
    toasts: Entity<ToastStack>,
    session: Entity<Session>,
    screens: Screens,
    /// The target the workspace's content stands on, so a session change can
    /// tell a gate flip worth a swap from a change that only repaints.
    shown: Target,
    /// The focus the next render hands the window, set by every `show` and
    /// taken by the first render after it.
    pending_focus: Option<Focus>,
    /// Whether the next render opens the search popup, asked when a route
    /// lands on the legacy Search destination (the start page).
    pending_search_open: bool,
    /// The demo dialog the showcase opens, owned here so it paints over the whole window,
    /// outside the workspace's cached and veiled subtree.
    dialog: bool,
    dialog_input: Entity<Input>,
    dialog_focus: ModalFocus,
    /// The navigation entrance's cleanup, which cancels the previous one.
    transition: Option<Task<()>>,
    focus: FocusHandle,
}

impl Root {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let trail = router::trail(cx);
        let appearance = cx.new(|cx| Appearance::new(window, cx));
        window.set_zoom(appearance.read(cx).scale(), cx);
        let toasts = cx.new(crate::chrome::ToastStack::new);
        let workspace = cx.new(Workspace::new);
        // The floating search popup rides on the state's search store, which
        // the title bar's field drives and the popup asks to fetch on render.
        let search = cx.new(SearchView::new);
        let title_bar = cx.new(|cx| TitleBar::new(toasts.clone(), search.clone(), cx));

        // The session decides what every destination shows; the sign-in view
        // reads it directly, the root only follows its events.
        let session = Session::global(cx);
        let sign_in = cx.new(|cx| SignInView::new(session.clone(), cx));
        let placeholder = cx.new(PlaceholderView::new);
        let dialog_input = cx.new(|cx| Input::new("Notes", cx));
        // The showcase opens the dialog through the root, so it paints over the whole window.
        let open_dialog: Opener = Rc::new(cx.listener(|this, _: &ClickEvent, window, cx| {
            this.dialog = true;
            this.dialog_focus.take_own(window, cx);
            cx.notify();
        }));
        let showcase =
            cx.new(|cx| ShowcaseView::new(appearance.clone(), toasts.clone(), open_dialog, cx));
        // The library screen rides on the state's own library entity and the
        // shell's toast stack; the entity was built after the toasts for it.
        let library = cx.new(|cx| LibraryView::new(toasts.clone(), cx));
        // The media details screen rides on the state's details store.
        let media = cx.new(MediaView::new);
        // The review screen rides on the state's review store.
        let review = cx.new(ReviewView::new);
        // The profile screen rides on the state's profile store.
        let profile = cx.new(|cx| ProfileView::new(toasts.clone(), cx));
        // The people pages ride on the state's character and staff stores.
        let character = cx.new(CharacterView::new);
        let staff = cx.new(StaffView::new);
        // The settings screen drives the shared appearance from its panes,
        // and speaks through the shell's toasts.
        let settings = cx.new(|cx| SettingsView::new(appearance.clone(), toasts.clone(), cx));
        // The home screen rides on the state's stores like the profile one.
        let home = cx.new(|cx| HomeView::new(toasts.clone(), cx));
        // The Explore screen rides on the state's per-shelf stores, which
        // fetch only when their page shows.
        let explore = cx.new(ExploreView::new);
        // The popup opens and closes itself; the root repaints its overlay
        // whenever that changes.
        cx.observe(&search, |_, _, cx| cx.notify()).detach();
        cx.observe(&profile, |_, _, cx| cx.notify()).detach();
        let screens = Screens {
            home,
            sign_in,
            showcase,
            placeholder,
            explore,
            library,
            media,
            review,
            settings,
            profile,
            character,
            staff,
            search,
        };

        cx.observe(&trail, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&trail, |this, _, event: &NavigationEvent, cx| {
            this.moved(event, cx);
        })
        .detach();

        cx.observe(&session, |this, _, cx| this.session_changed(cx))
            .detach();
        cx.subscribe(&session, |this, _, event: &SessionEvent, cx| {
            this.session_event(event, cx);
        })
        .detach();

        // The persisted font preference drives the UI typeface family; a
        // value loaded in the background repaints every window.
        let fonts = FontStore::global(cx);
        cx.observe(&fonts, |this, _, cx| this.sync_font(cx))
            .detach();

        // An automatic progress save speaks through the shell's toasts: the
        // tracker only formats the line, the views own the toast itself.
        cx.subscribe(&Tracker::global(cx), |this, _, event: &TrackerEvent, cx| {
            let TrackerEvent::ProgressSaved { message, .. } = event;
            this.toasts.update(cx, |stack, cx| {
                stack.push(
                    ToastRequest::new(message.clone()).tint(cx.theme().status_success),
                    cx,
                );
            });
        })
        .detach();

        // A focused element that leaves the page takes the focus with it, and the shell takes
        // it up again.
        cx.on_focus_lost(window, |_, window, cx| {
            if let Some(fallback) = ui::FocusFallback::get(cx) {
                window.focus(&fallback, cx);
            }
        })
        .detach();

        WindowBlur::update(window, cx);

        // The OS dark/light preference moved: a look that follows it re-fades the palette.
        let appearance_for_event = appearance.clone();
        window
            .observe_window_appearance(move |window, cx| {
                WindowBlur::update(window, cx);
                let reported = ThemeKind::reported(cx);
                let changed = ThemeKind::assumed() != Some(reported);
                if changed {
                    ThemeKind::assume(reported);
                    cx.refresh_windows();
                }
                appearance_for_event
                    .update(cx, |appearance, cx| appearance.system_changed(changed, cx));
            })
            .detach();

        // The OS reduce-motion preference flipped while the window was away:
        // a stillness that follows the system re-probes the platform when
        // the window becomes active again, instead of keeping a long-lived
        // portal listener alive.
        cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                return;
            }
            let (stillness, pace) = {
                let appearance = this.appearance.read(cx);
                (appearance.stillness(), appearance.pace())
            };
            if stillness != Stillness::System {
                return;
            }
            ui::motion::apply(stillness, pace, cx);
        })
        .detach();

        let mut root = Self {
            workspace,
            title_bar,
            trail,
            appearance,
            toasts,
            session,
            screens,
            shown: Target::SignIn,
            pending_focus: None,
            pending_search_open: false,
            dialog: false,
            dialog_input,
            dialog_focus: ModalFocus::new(cx),
            transition: None,
            focus: cx.focus_handle(),
        };
        let start = root.trail.read(cx).current();
        root.show(&start, cx);
        root.sync_font(cx);
        root
    }

    /// Applies the persisted font family to the UI global. A saved family the
    /// system no longer has falls back to the bundled Inter while the
    /// preference stays saved.
    fn sync_font(&mut self, cx: &mut Context<Self>) {
        let saved = FontStore::global(cx).read(cx).family().map(str::to_owned);
        let installed = saved.as_deref().is_some_and(|family| {
            cx.text_system()
                .all_font_names()
                .iter()
                .any(|name| name == family)
        });
        let family = saved.filter(|_| installed);
        ui::set_font_family(family.as_deref(), cx);
    }

    /// Whether an account is signed in, straight from the session: the root
    /// keeps no mirrored copy.
    fn signed_in(&self, cx: &App) -> bool {
        matches!(self.session.read(cx).state(), SessionState::SignedIn(_))
    }

    /// The bar's options this frame: the sidebar's state, the history's reach
    /// and whether the shell stands behind the gate.
    fn options(&self, cx: &Context<Self>) -> TitleBarOptions {
        let navigation = self.trail.read(cx);
        TitleBarOptions {
            sidebar_open: self.workspace.read(cx).sidebar_open(cx),
            can_go_back: navigation.can_go_back(),
            can_go_forward: navigation.can_go_forward(),
            gated: !self.signed_in(cx),
            content: None,
        }
    }

    /// Shows the view `destination` resolves to, without an entrance. A gate
    /// flip is not a navigation: the focus goes to the view the session asked
    /// for, and the workspace goes bare behind the gate.
    fn show(&mut self, destination: &Destination, cx: &mut Context<Self>) {
        let target = target(destination, self.signed_in(cx));
        // Leaving the library closes its editor: a navigation away dismisses.
        if matches!(self.shown, Target::Library) && target != Target::Library {
            self.screens
                .library
                .update(cx, |library, cx| library.dismiss(cx));
        }
        // Leaving Explore discards an open advanced filter draft.
        if matches!(self.shown, Target::Explore) && target != Target::Explore {
            self.screens
                .explore
                .update(cx, |explore, cx| explore.dismiss(cx));
        }
        let view: AnyView = match target {
            Target::Home => {
                self.screens
                    .home
                    .update(cx, |view, cx| view.show(destination, cx));
                self.screens.home.clone().into()
            }
            Target::SignIn => self.screens.sign_in.clone().into(),
            Target::Showcase => self.screens.showcase.clone().into(),
            Target::Explore => {
                self.screens
                    .explore
                    .update(cx, |view, cx| view.show(destination, cx));
                self.screens.explore.clone().into()
            }
            Target::Library => {
                // A navigation lands a fresh page: the open editor, if any,
                // does not survive it.
                self.screens.library.update(cx, |library, cx| {
                    library.show(destination, cx);
                    library.dismiss(cx);
                });
                self.screens.library.clone().into()
            }
            Target::Media => {
                let Destination::Media(kind, id) = destination else {
                    unreachable!("Target::Media stands for a Media destination");
                };
                self.screens
                    .media
                    .update(cx, |view, cx| view.show(*kind, id.clone(), cx));
                self.screens.media.clone().into()
            }
            Target::Review => {
                let Destination::Review(kind, id) = destination else {
                    unreachable!("Target::Review stands for a Review destination");
                };
                self.screens
                    .review
                    .update(cx, |view, cx| view.show(*kind, id.clone(), cx));
                self.screens.review.clone().into()
            }
            Target::Profile => {
                self.screens
                    .profile
                    .update(cx, |view, cx| view.show(destination, cx));
                self.screens.profile.clone().into()
            }
            Target::Character => {
                self.screens
                    .character
                    .update(cx, |view, cx| view.show(destination, cx));
                self.screens.character.clone().into()
            }
            Target::Staff => {
                self.screens
                    .staff
                    .update(cx, |view, cx| view.show(destination, cx));
                self.screens.staff.clone().into()
            }
            Target::Settings => {
                self.screens
                    .settings
                    .update(cx, |view, cx| view.show(destination, cx));
                self.screens.settings.clone().into()
            }
            Target::Search => {
                // A route to Search opens the floating search popup over the
                // Home page; the popup itself is the surface.
                self.screens
                    .home
                    .update(cx, |view, cx| view.show(&Destination::Home, cx));
                self.pending_search_open = true;
                self.screens.home.clone().into()
            }
            Target::Placeholder => {
                self.screens.placeholder.update(cx, |placeholder, cx| {
                    placeholder.show(destination.clone(), cx)
                });
                self.screens.placeholder.clone().into()
            }
        };
        self.workspace.update(cx, |workspace, cx| {
            workspace.set_content(view, None, true, cx)
        });
        self.shown = target;
        self.pending_focus = Some(match target {
            Target::Home => Focus::Home,
            Target::SignIn => Focus::Gate,
            Target::Explore => Focus::Explore,
            Target::Library => Focus::Library,
            Target::Media => Focus::Media,
            Target::Review => Focus::Review,
            Target::Profile => Focus::Profile,
            Target::Character => Focus::Character,
            Target::Staff => Focus::Staff,
            Target::Settings | Target::Showcase | Target::Search | Target::Placeholder => {
                Focus::Workspace
            }
        });
        self.follow_focus_fallback(cx);
        cx.notify();
    }

    /// Points the keyboard's fallback at the view on screen: the gate behind the sign-in, the
    /// workspace everywhere else. Without it, a focused element that leaves the page leaves the
    /// window with nothing to hand the keyboard back to, and the focus-lost handler dies.
    fn follow_focus_fallback(&self, cx: &mut App) {
        let fallback = match self.shown {
            Target::Home => Some(self.screens.home.read(cx).focus_handle(cx)),
            Target::SignIn => Some(self.screens.sign_in.read(cx).focus_handle()),
            Target::Explore => Some(self.screens.explore.read(cx).focus_handle(cx)),
            Target::Library => Some(self.screens.library.read(cx).focus_handle(cx)),
            Target::Media => Some(self.screens.media.read(cx).focus_handle(cx)),
            Target::Review => Some(self.screens.review.read(cx).focus_handle(cx)),
            Target::Profile => Some(self.screens.profile.read(cx).focus_handle(cx)),
            Target::Character => Some(self.screens.character.read(cx).focus_handle(cx)),
            Target::Staff => Some(self.screens.staff.read(cx).focus_handle(cx)),
            Target::Settings | Target::Showcase | Target::Search | Target::Placeholder => {
                Some(self.workspace.read(cx).focus_handle())
            }
        };
        ui::FocusFallback::set(fallback, cx);
    }

    /// Moves to the destination the navigation history landed on, playing the page entrance and
    /// clearing it once the span is over. A stored task cancels the previous cleanup, so two
    /// moves in quick succession never fight over one transition.
    fn moved(&mut self, event: &NavigationEvent, cx: &mut Context<Self>) {
        let NavigationEvent::Moved(destination) = event;
        self.show(destination, cx);
        let span = self
            .workspace
            .update(cx, |workspace, cx| workspace.reveal_content(cx));
        self.transition = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(span).await;
            this.update(cx, |this, cx| {
                this.transition = None;
                this.workspace
                    .update(cx, |workspace, cx| workspace.finish_transition(cx));
            })
            .ok();
        }));
    }

    /// The session's data moved: the destination on screen may now resolve to
    /// another view. Only a real flip swaps the content and refocuses — a gate
    /// flip is not a navigation, so no entrance plays.
    fn session_changed(&mut self, cx: &mut Context<Self>) {
        let destination = self.trail.read(cx).current();
        let next = target(&destination, self.signed_in(cx));
        if next != self.shown {
            // A gate flip is not a navigation, so no entrance plays: clear any one still in
            // flight, or the swap would be caught under the previous page's fade.
            self.transition = None;
            self.workspace
                .update(cx, |workspace, cx| workspace.finish_transition(cx));
            self.show(&destination, cx);
        } else {
            cx.notify();
        }
    }

    /// Session events that mean more than new data: sign-out clears the
    /// trail, credential trouble speaks before it does.
    fn session_event(&mut self, event: &SessionEvent, cx: &mut Context<Self>) {
        match event {
            SessionEvent::SignedIn => {
                // A sign-in (or a restore that completes) lands on the
                // session's start page: the gate destination is replaced, so
                // Back never returns to the gate and the account arm keeps
                // standing behind an explicit `Destination::SignIn`.
                router::replace(crate::start_destination(cx), cx);
            }
            SessionEvent::SignedOut => router::reset(Destination::SignIn, cx),
            SessionEvent::AuthFailed { reason } => {
                // The matching `SignedOut` arrives right after; the reset is
                // idempotent, so speaking first costs nothing.
                self.toasts.update(cx, |stack, cx| {
                    stack.push(
                        ToastRequest::new("AniList rejected the credentials; sign in again.")
                            .detail(reason.clone())
                            .tint(cx.theme().status_error),
                        cx,
                    );
                });
                router::reset(Destination::SignIn, cx);
            }
            SessionEvent::Expired => {
                self.toasts.update(cx, |stack, cx| {
                    stack.push(
                        ToastRequest::new("Your session expired; sign in again.")
                            .tint(cx.theme().status_warning),
                        cx,
                    );
                });
                // The following `SignedOut` clears the trail.
            }
            SessionEvent::ExpiringSoon { days } => {
                let days = *days;
                self.toasts.update(cx, |stack, cx| {
                    stack.push(
                        ToastRequest::new(format!("Your session expires in {days} days."))
                            .tint(cx.theme().status_warning),
                        cx,
                    );
                });
            }
            SessionEvent::RestoreFailed { .. } => {
                // The session already holds `Failed(reason)`; the gate renders it.
            }
        }
    }

    /// Opens a destination through the navigation guard: signed out, only the
    /// gate and the unlisted dev showcase are reachable, so a shortcut aimed
    /// at an account page never moves the trail.
    fn open(&mut self, destination: Destination, cx: &mut Context<Self>) {
        if !self.signed_in(cx)
            && !matches!(destination, Destination::SignIn | Destination::Showcase)
        {
            return;
        }
        router::navigate(destination, cx);
    }

    /// Android's Back button (or the bound Escape key on Android) closes the
    /// topmost shell layer first, then walks history, and finally leaves the
    /// app at the root. Desktop keeps its existing history-only handling.
    fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Desktop keeps its existing history-only behaviour; the layered
        // dismiss-and-quit sequence is Android's hardware/gesture Back.
        if cx.platform_info().os != gpui::OperatingSystem::Android {
            router::back(cx);
            return;
        }
        if self.dialog {
            self.dialog_focus.release(window, cx);
            self.dialog = false;
            cx.notify();
            return;
        }
        if self.screens.search.read(cx).is_visible() {
            self.screens
                .search
                .update(cx, |view, cx| view.close(window, cx));
            return;
        }
        if self
            .workspace
            .update(cx, |workspace, cx| workspace.close_drawer_on_back(cx))
        {
            return;
        }
        if self.trail.read(cx).can_go_back() {
            router::back(cx);
            return;
        }
        cx.quit();
    }

    /// The demo dialog, with a field, an aside and the two answers. Opening takes the focus
    /// with it and every close hands it back, so the dialog's focus lives in a `ModalFocus`
    /// rather than a bare handle.
    fn dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Modal {
        let dismiss = cx.listener(|this, _, window, cx| {
            this.dialog_focus.release(window, cx);
            this.dialog = false;
            cx.notify();
        });
        let save = cx.listener(|this, _, window, cx| {
            this.dialog_focus.release(window, cx);
            this.dialog = false;
            cx.notify();
        });

        self.dialog_focus.enter(window, cx);
        Modal::new("showcase-dialog", "Edit list entry")
            .detail("A dialog with a field, answers and an aside.")
            .child(self.dialog_input.clone())
            .aside(Checkbox::new("showcase-dialog-private", false).label("Private"))
            .action(
                ui::Button::new("showcase-dialog-cancel")
                    .ghost()
                    .label("Cancel")
                    .on_click(dismiss),
            )
            .action(
                ui::Button::new("showcase-dialog-save")
                    .primary()
                    .label("Save")
                    .on_click(save),
            )
            .close_button()
            .focus(self.dialog_focus.handle())
            .on_dismiss(cx.listener(|this, _, window, cx| {
                this.dialog_focus.release(window, cx);
                this.dialog = false;
                cx.notify();
            }))
    }
}

impl Render for Root {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        window.set_rem_size(cx.theme().font_size);
        window.set_zoom(self.appearance.read(cx).scale(), cx);

        ui::publish_compact(window, cx);
        let insets = window.insets().effective();

        // The shell loses its sidebar behind the gate; the flag moves only on
        // a change, so the workspace never repaints for nothing.
        self.workspace.update(cx, |workspace, cx| {
            workspace.set_bare(!self.signed_in(cx), cx);
        });

        let options = self.options(cx);
        self.title_bar
            .update(cx, |bar, cx| bar.set_options(options, cx));

        // The focus the last `show` asked for goes to the window here, once
        // the view it names is in the tree.
        match self.pending_focus.take() {
            Some(Focus::Home) => {
                let home = self.screens.home.read(cx).focus_handle(cx);
                window.focus(&home, cx);
            }
            Some(Focus::Gate) => {
                let gate = self.screens.sign_in.read(cx).focus_handle();
                window.focus(&gate, cx);
            }
            Some(Focus::Explore) => {
                let explore = self.screens.explore.read(cx).focus_handle(cx);
                window.focus(&explore, cx);
            }
            Some(Focus::Library) => {
                let library = self.screens.library.read(cx).focus_handle(cx);
                window.focus(&library, cx);
            }
            Some(Focus::Media) => {
                let media = self.screens.media.read(cx).focus_handle(cx);
                window.focus(&media, cx);
            }
            Some(Focus::Review) => {
                let review = self.screens.review.read(cx).focus_handle(cx);
                window.focus(&review, cx);
            }
            Some(Focus::Profile) => {
                let profile = self.screens.profile.read(cx).focus_handle(cx);
                window.focus(&profile, cx);
            }
            Some(Focus::Character) => {
                let character = self.screens.character.read(cx).focus_handle(cx);
                window.focus(&character, cx);
            }
            Some(Focus::Staff) => {
                let staff = self.screens.staff.read(cx).focus_handle(cx);
                window.focus(&staff, cx);
            }
            Some(Focus::Workspace) => {
                let workspace = self.workspace.read(cx).focus_handle();
                window.focus(&workspace, cx);
            }
            None => {}
        }
        // A route that landed on the legacy Search destination opens the
        // floating search popup over the page.
        if std::mem::take(&mut self.pending_search_open) {
            self.screens
                .search
                .update(cx, |view, cx| view.open(None, window, cx));
        }
        // The fallback stays pointed at the view on screen, so it is always where the keyboard
        // comes back to, even after a session flip that did not move the trail.
        self.follow_focus_fallback(cx);

        let theme = *cx.theme();
        let appearance = backdrop(theme.blur_window, theme.transparent);
        window.set_background_appearance(appearance);
        // The chrome rounds its own corners where it meets the window's, since GPUI cannot clip
        // a subtree to a rounded parent.
        let radius = window_radius(window, cx);
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        window.set_client_corner_radii(gpui::Corners::all(radius.unwrap_or_default()));

        let dialog = self.dialog.then(|| deferred(self.dialog(window, cx)));
        let about_popup = self
            .screens
            .profile
            .update(cx, |profile, cx| profile.about_overlay(window, cx));

        let root = div()
            .id("root")
            .role(Role::Application)
            .relative()
            .flex()
            .flex_col()
            .w_full()
            .h_full()
            .when(
                insets.top > gpui::px(0.)
                    || insets.bottom > gpui::px(0.)
                    || insets.left > gpui::px(0.)
                    || insets.right > gpui::px(0.),
                |root| {
                    root.pt(insets.top)
                        .pr(insets.right)
                        .pb(insets.bottom)
                        .pl(insets.left)
                },
            )
            .when_some(radius, |root, radius| {
                root.rounded(radius).overflow_hidden()
            })
            .when(!theme.transparent, |root| root.bg(theme.background))
            .text_color(theme.foreground)
            .font(gpui::font(ui::font_family(cx)))
            .key_context(shell_context(WORKSPACE_CONTEXT))
            .track_focus(&self.focus)
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Back),
                |_, _, cx| router::back(cx),
            )
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Forward),
                |_, _, cx| router::forward(cx),
            )
            // Browser-style middle-button auto-scrolling, owned window-wide: any press ends the
            // one under way, a held-and-dragged middle press ends on its release wherever it
            // comes up, escape cancels it, and the pointer follows it from anywhere.
            .capture_any_mouse_down(|_, window, cx| {
                if ui::MiddleScroll::cancel(cx) {
                    window.refresh();
                    cx.stop_propagation();
                }
            })
            .capture_any_mouse_up(|event, window, cx| {
                if event.button == MouseButton::Middle
                    && ui::MiddleScroll::release(event.position, cx)
                {
                    window.refresh();
                }
            })
            .on_mouse_up_out(MouseButton::Middle, |event, window, cx| {
                if ui::MiddleScroll::release(event.position, cx) {
                    window.refresh();
                }
            })
            .capture_key_down(|event, window, cx| {
                if event.keystroke.key == "escape" && ui::MiddleScroll::cancel(cx) {
                    window.refresh();
                    cx.stop_propagation();
                }
            })
            .on_mouse_move(|event, window, cx| {
                ui::MiddleScroll::follow(event.position, window, cx);
            })
            .on_action(cx.listener(|this, _: &NavigateBack, window, cx| this.back(window, cx)))
            .on_action(|_: &NavigateForward, _, cx| router::forward(cx))
            .on_action(cx.listener(|this, _: &OpenHome, _, cx| this.open(Destination::Home, cx)))
            .on_action(|_: &OpenShowcase, _, cx| router::navigate(Destination::Showcase, cx))
            .on_action(cx.listener(|this, _: &OpenSearch, window, cx| {
                if !this.signed_in(cx) {
                    return;
                }
                this.screens
                    .search
                    .update(cx, |view, cx| view.open(None, window, cx));
            }))
            .on_action(cx.listener(|this, _: &OpenSettings, _, cx| {
                if this.signed_in(cx) {
                    router::open_settings(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &OpenNotifications, _, cx| {
                this.title_bar
                    .update(cx, |bar, cx| bar.open_notifications(cx));
            }))
            .on_action(cx.listener(|this, _: &OpenActivity, _, cx| {
                this.title_bar.update(cx, |bar, cx| bar.open_activity(cx));
            }))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| {
                this.workspace
                    .update(cx, |workspace, cx| workspace.toggle_sidebar(cx))
            }))
            .on_action(|_: &Quit, _, cx| cx.quit())
            .on_action(|_: &CloseWindow, window, _| window.remove_window())
            .on_action(|_: &MinimizeWindow, window, _| window.minimize_window())
            .on_action(|_: &ZoomWindow, window, _| window.zoom_window())
            .on_action(|_: &ToggleWindowFullscreen, window, _| window.toggle_fullscreen())
            .on_action(cx.listener(|this, _: &IncreaseFontSize, _, cx| {
                this.appearance.update(cx, |appearance, cx| {
                    appearance.set_font(appearance.look().font + FONT_STEP, cx)
                })
            }))
            .on_action(cx.listener(|this, _: &DecreaseFontSize, _, cx| {
                this.appearance.update(cx, |appearance, cx| {
                    appearance.set_font(appearance.look().font - FONT_STEP, cx)
                })
            }))
            .on_action(cx.listener(|this, _: &ResetFontSize, _, cx| {
                this.appearance.update(cx, |appearance, cx| {
                    appearance.set_font(ui::Look::default().font, cx)
                })
            }))
            .child(
                self.title_bar.clone().cached(
                    StyleRefinement::default()
                        .w_full()
                        .h(crate::chrome::title_bar_height(window, cx))
                        .flex_none(),
                ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .child(self.workspace.clone()),
            )
            // The toasts stand over the whole window, deferred so they paint above the shell.
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .child(deferred(self.toasts.clone())),
            )
            // The global search popup floats over the whole window, the way
            // macOS Finder/Spotlight panes do. It stays in the tree through its
            // exit animation, then the shell drops it once it has faded away.
            .when(self.screens.search.read(cx).is_visible(), |root| {
                root.child(deferred(self.screens.search.clone()))
            })
            // The profile About popup floats over the whole window the same way,
            // so it centres on the window rather than on the workspace beside
            // the sidebar.
            .when_some(about_popup, |root, popup| root.child(deferred(popup)))
            .children(dialog)
            .child(lingers());
        // Under client-side decorations no compositor supplies resize borders, so the
        // frame lays invisible drag strips on every untiled edge and corner; each calls
        // `start_window_resize`, which the window manager honours. It draws nothing under
        // server decorations or while maximized, and skips edges the compositor tiled.
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        let root = root.child(WindowFrame::new());
        root
    }
}
