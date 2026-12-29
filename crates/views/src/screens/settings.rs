//! The Settings screen: a section rail over the seven [`SettingsPage`]
//! panes.
//!
//! - **Appearance** is functional: the theme switch that lived on the title
//!   bar drives the shared [`Appearance`] from here, beside the corner
//!   rounding, row size, accent tint, font family, text size, and the motion
//!   controls.
//! - **Accounts** is functional: the signed-in account and the AniList
//!   options the API lets the user set, saved through `UpdateUser` with the
//!   library save's optimistic-apply-and-revert discipline.
//! - **Keybinds** lists the real shortcut table with its keys (display-only;
//!   rebinding is a later feature).
//! - **Storage** reports the data folder, the database sizes and the image
//!   cache, with a confirmed clear action.
//! - **Sync** says plainly that AniList is the source of truth and when the
//!   libraries load; the library page's header owns the reload action.
//! - **General** has nothing real to offer yet and says so.
//! - **About** carries the app's version and its factual credits.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::path::Path;

use gpui::accesskit::Role;
use gpui::prelude::*;
use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, FocusHandle, Focusable, PathPromptOptions,
    Render, ScrollHandle, SharedString, Task, Window, div,
};
use input::{Section, Shortcut, shortcuts};
use router::{Destination, SettingsPage};
use state::{
    AccountEvent, AccountSettings, FontStore, Notifications, Session, StartPage, StartPageStore,
    THRESHOLD_STEP, Tracker, TraySettingStore, UserOptionsPatch, clear_image_cache, data_dir,
    dir_size, file_size, image_cache_files, image_cache_root, size_label,
};
use ui::{
    ActiveTheme as _, Avatar, Button, Field, IconButton, Input, Kbd, Label, Menu, MenuItem,
    MenuSearch, Modal, ModalFocus, Pace, Picker, Popovers, Rounding, RowSize, SCALE_STEP, Scroller,
    Separator, Stillness, Switch, TabBar, Text, ThemeKind, Vacancy,
};

use crate::chrome::Chrome;
use crate::chrome::toasts::{ToastRequest, ToastStack};
use crate::shared::PageHeader;
use crate::shared::appearance::{Appearance, Tint};

/// How the pane's async storage facts stand.
enum StorageLoad {
    /// Not started, or nothing asked yet.
    Idle,
    /// A walk is under way.
    Loading,
    /// The last walk's numbers.
    Ready(StorageFacts),
}

/// The numbers the Storage pane shows, measured off-thread.
#[derive(Clone, Copy, Debug)]
struct StorageFacts {
    state_db_bytes: u64,
    cache_db_bytes: u64,
    image_cache_bytes: u64,
    image_cache_files: u64,
}

pub(crate) struct SettingsView {
    /// The look the Appearance pane drives; shared with the whole shell.
    appearance: Entity<Appearance>,
    /// The section on show.
    page: SettingsPage,
    scrollbar: Entity<ui::Scrollbar>,
    /// The signed-in session: the Accounts pane reads the viewer from it.
    session: Entity<Session>,
    /// The account-options save, with its events for the toasts.
    account: Entity<AccountSettings>,
    /// The shell's toast stack, for the save and cache answers.
    toasts: Entity<ToastStack>,
    /// The pane's own popover group, for the option pickers.
    popovers: Popovers,
    /// The timezone field, saved explicitly.
    timezone: Entity<Input>,
    /// The playback tracker: the Tracking pane drives the same config the
    /// chip's popover does, so the two stay in sync by construction.
    tracker: Entity<Tracker>,
    /// The persisted start-page preference, for the General pane's picker.
    start_page: Entity<StartPageStore>,
    /// The persisted font preference, for the Appearance pane's picker.
    fonts: Entity<FontStore>,
    /// The font picker's search field, whose query filters the family list.
    font_search: MenuSearch,
    /// The font picker's menu scrollbar.
    font_scrollbar: Entity<ui::Scrollbar>,
    /// The system-tray preference, for the Tracking pane's tray toggle.
    tray: Entity<TraySettingStore>,
    /// The notifications store, for the General pane's desktop toggle.
    notifications: Entity<Notifications>,
    /// The tracker's three text fields, committed with the chip's
    /// parse-or-keep semantics.
    vlc_port: Entity<Input>,
    vlc_password: Entity<Input>,
    mpv_socket: Entity<Input>,
    /// The storage numbers, measured when the pane asks.
    storage: StorageLoad,
    /// The pending storage measurement; replacing it cancels the last one.
    storage_task: Option<Task<()>>,
    /// The confirm the modal stands for, if one is open.
    confirm: Option<Confirm>,
    /// The confirm modal's focus, taken and released with it.
    confirm_focus: ModalFocus,
    focus: FocusHandle,
}

/// What the open confirm modal asks about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Confirm {
    /// Signing out of AniList.
    SignOut,
    /// Emptying the image cache.
    ClearCache,
}

impl Focusable for SettingsView {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl SettingsView {
    pub fn new(
        appearance: Entity<Appearance>,
        toasts: Entity<ToastStack>,
        cx: &mut Context<Self>,
    ) -> Self {
        // The pane repaints when the appearance moves: the theme switch, the
        // text size and the accent all live on it.
        cx.observe(&appearance, |_, _, cx| cx.notify()).detach();
        // The page margins the chrome publishes move this page, so it
        // repaints when they do.
        let chrome = Chrome::entity(cx);
        cx.observe(&chrome, |_, _, cx| cx.notify()).detach();
        // The Accounts pane answers the session and the save store.
        let session = Session::global(cx);
        cx.observe(&session, |_, _, cx| cx.notify()).detach();
        // The General and Tracking panes' toggles follow their persisted
        // stores: a preference loaded from the kv row in the background
        // repaints the switch that shows it.
        let tray = TraySettingStore::global(cx);
        cx.observe(&tray, |_, _, cx| cx.notify()).detach();
        let notifications = Notifications::global(cx);
        cx.observe(&notifications, |_, _, cx| cx.notify()).detach();
        let account = AccountSettings::global(cx);
        cx.observe(&account, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&account, |this, _, event: &AccountEvent, cx| {
            this.account_event(event, cx);
        })
        .detach();
        let me = cx.entity_id();
        let scrollbar = cx.new(|_| {
            ui::Scrollbar::new(ScrollHandle::new())
                .passive()
                .watching(me)
        });
        let font_scrollbar = cx.new(|_| ui::Scrollbar::inset().watching(me));
        let font_search = MenuSearch::new("Search fonts", cx);
        let fonts = FontStore::global(cx);
        cx.observe(&fonts, |_, _, cx| cx.notify()).detach();
        // The timezone field starts with the stored value, or empty.
        let current_timezone = session
            .read(cx)
            .viewer()
            .and_then(|viewer| viewer.options.timezone.clone())
            .unwrap_or_default();
        let timezone = cx.new(|cx| {
            let mut input = Input::new("HH:MM offset, like -05:00", cx).name("Timezone");
            input.set_text(current_timezone, cx);
            input
        });
        let confirm_focus = ModalFocus::new(cx);
        // The General pane's start-page picker answers the preference store.
        let start_page = StartPageStore::global(cx);
        cx.observe(&start_page, |_, _, cx| cx.notify()).detach();
        // The tracker's fields start with the stored configuration.
        let tracker = Tracker::global(cx);
        cx.observe(&tracker, |_, _, cx| cx.notify()).detach();
        let config = tracker.read(cx).config().clone();
        let vlc_port = cx.new(|cx| {
            let mut input = Input::new("8080", cx).name("VLC port");
            input.set_text(config.vlc.port.to_string(), cx);
            input
        });
        let vlc_password = cx.new(|cx| {
            let mut input = Input::new("Lua HTTP password", cx).masked();
            input.set_text(config.vlc.password.clone(), cx);
            input
        });
        let mpv_socket = cx.new(|cx| {
            let mut input = Input::new("Socket path", cx).name("mpv socket path");
            input.set_text(config.mpv.socket_path.clone(), cx);
            input
        });
        let page = match router::trail(cx).read(cx).current() {
            Destination::Settings(page) => page,
            _ => SettingsPage::General,
        };
        Self {
            appearance,
            page,
            scrollbar,
            session,
            account,
            toasts,
            popovers: Popovers::default(),
            timezone,
            tracker,
            start_page,
            fonts,
            font_search,
            font_scrollbar,
            tray,
            notifications,
            vlc_port,
            vlc_password,
            mpv_socket,
            storage: StorageLoad::Idle,
            storage_task: None,
            confirm: None,
            confirm_focus,
            focus: cx.focus_handle(),
        }
    }

    /// Shows the section `destination` names, or stays put when the trail
    /// moved without one (a gate flip on the way out, say). The Storage
    /// pane measures the folder the first time it is asked for.
    pub fn show(&mut self, destination: &Destination, cx: &mut Context<Self>) {
        if let Destination::Settings(page) = destination {
            let changed = self.page != *page;
            self.page = *page;
            if self.page == SettingsPage::Storage && matches!(self.storage, StorageLoad::Idle) {
                self.measure_storage(cx);
            }
            if changed {
                cx.notify();
            }
        }
    }

    // ------------------------------------------------------------- events

    /// A save concluded: speak once, and refresh what the panes render.
    fn account_event(&mut self, event: &AccountEvent, cx: &mut Context<Self>) {
        let (label, tint, icon, detail) = match event {
            AccountEvent::Saved => (
                "Account settings saved",
                cx.theme().status_success,
                "icons/circle-check.svg",
                None,
            ),
            AccountEvent::SaveFailed { reason } => (
                "AniList refused the change",
                cx.theme().status_error,
                "icons/circle-alert.svg",
                Some(reason.clone()),
            ),
        };
        let mut toast = ToastRequest::new(label).icon(icons::path(icon)).tint(tint);
        if let Some(detail) = detail {
            toast = toast.detail(detail);
        }
        self.toasts.update(cx, |stack, cx| stack.push(toast, cx));
        cx.notify();
    }

    /// Saves one changed option: the patch carries only that field, so the
    /// mutation's variables hold just the change.
    fn save_option(&mut self, patch: UserOptionsPatch, cx: &mut Context<Self>) {
        self.account.update(cx, |store, cx| store.save(patch, cx));
    }

    /// The signed-in viewer, if the session holds one.
    fn viewer(&self, cx: &App) -> Option<state::Viewer> {
        self.session.read(cx).viewer().cloned()
    }

    // ------------------------------------------------------------ storage

    /// Measures the databases and the image cache off-thread.
    fn measure_storage(&mut self, cx: &mut Context<Self>) {
        let folder = data_dir(cx);
        let image_cache = image_cache_root(cx);
        self.storage = StorageLoad::Loading;
        cx.notify();
        let task = cx.spawn(async move |this, cx| {
            let state_db = cx
                .background_executor()
                .spawn({
                    let path = folder.join(state::STATE_DB);
                    async move { file_size(&path) }
                })
                .await;
            let cache_db = cx
                .background_executor()
                .spawn({
                    let path = folder.join(state::CACHE_DB);
                    async move { file_size(&path) }
                })
                .await;
            let images = cx
                .background_executor()
                .spawn({
                    let image_cache = image_cache.clone();
                    async move { dir_size(&image_cache) }
                })
                .await;
            let files = image_cache_files(&image_cache);
            this.update(cx, |this, cx| {
                this.storage = StorageLoad::Ready(StorageFacts {
                    state_db_bytes: state_db,
                    cache_db_bytes: cache_db,
                    image_cache_bytes: images,
                    image_cache_files: files,
                });
                cx.notify();
            })
            .ok();
        });
        self.storage_task = Some(task);
    }

    /// Empties the image cache, after the confirm; the answer is a toast.
    fn clear_cache(&mut self, cx: &mut Context<Self>) {
        let task = clear_image_cache(cx);
        cx.spawn(async move |this, cx| {
            let cleared = task.await.unwrap_or(0);
            this.update(cx, |this, cx| {
                this.toasts.update(cx, |stack, cx| {
                    stack.push(
                        ToastRequest::new(format!(
                            "Cleared {cleared} image{} from the cache",
                            if cleared == 1 { "" } else { "s" }
                        ))
                        .icon(icons::path("icons/circle-check.svg"))
                        .tint(cx.theme().status_success),
                        cx,
                    );
                });
                this.measure_storage(cx);
            })
            .ok();
        })
        .detach();
    }

    // --------------------------------------------------------------- font

    /// Opens the file picker for a font file, registers its bytes with the
    /// text system and selects the family it added.
    fn load_font_file(&mut self, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(SharedString::new_static("Load font")),
        });
        cx.spawn(async move |this, cx| {
            let picked = match receiver.await {
                Ok(Ok(Some(mut paths))) => paths.pop(),
                Ok(Ok(None)) | Err(_) => None,
                Ok(Err(error)) => {
                    this.update(cx, |this, cx| {
                        this.font_error(format!("Could not open the font picker: {error}"), cx);
                    })
                    .ok();
                    return;
                }
            };
            let Some(path) = picked else {
                return;
            };
            if !is_font_path(&path) {
                this.update(cx, |this, cx| {
                    this.font_error("Choose a .ttf, .otf or .ttc font file.".to_owned(), cx);
                })
                .ok();
                return;
            }
            let path_text = path.to_string_lossy().into_owned();
            let read = cx
                .background_executor()
                .spawn(async move {
                    let bytes = std::fs::read(&path).map_err(|error| error.to_string())?;
                    let parsed = crate::shared::font_file::family_name(&bytes);
                    Ok::<_, String>((bytes, parsed))
                })
                .await;
            let (bytes, parsed) = match read {
                Ok(loaded) => loaded,
                Err(error) => {
                    this.update(cx, |this, cx| {
                        this.font_error(format!("Could not read the font file: {error}"), cx);
                    })
                    .ok();
                    return;
                }
            };
            match cx.update(|cx| register_font(cx, bytes, parsed)) {
                Ok(family) => {
                    this.update(cx, |this, cx| {
                        FontStore::global(cx).update(cx, |store, cx| {
                            store.set_file(path_text, family.clone(), cx);
                        });
                        this.font_loaded(&family, cx);
                    })
                    .ok();
                }
                Err(error) => {
                    this.update(cx, |this, cx| this.font_error(error, cx)).ok();
                }
            }
        })
        .detach();
    }

    /// Speaks a failed font load through the shell's toast stack.
    fn font_error(&mut self, reason: String, cx: &mut Context<Self>) {
        self.toasts.update(cx, |stack, cx| {
            stack.push(
                ToastRequest::new("Could not load the font")
                    .detail(reason)
                    .icon(icons::path("icons/circle-alert.svg"))
                    .tint(cx.theme().status_error),
                cx,
            );
        });
    }

    /// Speaks a loaded custom font through the shell's toast stack.
    fn font_loaded(&mut self, family: &str, cx: &mut Context<Self>) {
        self.toasts.update(cx, |stack, cx| {
            stack.push(
                ToastRequest::new(format!("Font set to {family}"))
                    .icon(icons::path("icons/circle-check.svg"))
                    .tint(cx.theme().status_success),
                cx,
            );
        });
    }

    // -------------------------------------------------------------- modal

    /// Opens the confirm modal for `what`, taking the modal focus with it.
    fn confirm(&mut self, what: Confirm, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm = Some(what);
        self.confirm_focus.take_own(window, cx);
        cx.notify();
    }

    /// Closes the confirm modal, handing the focus back.
    fn dismiss_confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm_focus.release(window, cx);
        self.confirm = None;
        cx.notify();
    }

    /// The confirm modal, in the shell's dialog shape: the question, the
    /// answer and the way out.
    fn confirm_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Modal {
        let (title, detail, confirm_label, destructive) = match self.confirm {
            Some(Confirm::SignOut) => (
                "Sign out of AniList?",
                "Your lists stay on AniList; this app forgets the account on \
                 this machine.",
                "Sign out",
                true,
            ),
            Some(Confirm::ClearCache) => (
                "Clear the image cache?",
                "Covers and artwork are downloaded again as the pages ask for \
                 them.",
                "Clear cache",
                false,
            ),
            None => unreachable!("the modal only renders while a confirm is open"),
        };
        let dismiss = cx.listener(|this, _, window, cx| this.dismiss_confirm(window, cx));
        let confirm = cx.listener(|this, _: &ClickEvent, window, cx| {
            let what = this.confirm.take();
            this.confirm_focus.release(window, cx);
            match what {
                Some(Confirm::SignOut) => {
                    this.session.update(cx, |session, cx| session.sign_out(cx));
                }
                Some(Confirm::ClearCache) => this.clear_cache(cx),
                None => {}
            }
        });
        self.confirm_focus.enter(window, cx);
        Modal::new("settings-confirm", title)
            .detail(detail)
            .action(
                Button::new("settings-confirm-cancel")
                    .ghost()
                    .label("Cancel")
                    .on_click(dismiss),
            )
            .action(
                Button::new("settings-confirm-go")
                    .when(destructive, Button::destructive)
                    .label(confirm_label)
                    .on_click(confirm),
            )
            .close_button()
            .focus(self.confirm_focus.handle())
            .on_dismiss(cx.listener(|this, _, window, cx| this.dismiss_confirm(window, cx)))
    }

    // --------------------------------------------------------------- rail

    /// The section rail: one ghost tab per [`SettingsPage`], each with its
    /// icon and name, the one on show lit. A click navigates, so the trail,
    /// Back and the remembered page all follow.
    fn rail(&self, _cx: &Context<Self>) -> AnyElement {
        let items = SettingsPage::ALL.map(|page| {
            Button::new(SharedString::from(format!(
                "settings-section-{}",
                page.id()
            )))
            .small()
            .ghost()
            .icon(page.icon())
            .label(page.name())
            .selected(page == self.page)
            .on_click(move |_, _, cx| router::navigate(Destination::Settings(page), cx))
        });
        TabBar::new("settings-rail")
            .name("Settings sections")
            .items(items)
            .into_any_element()
    }

    /// The pane of the section on show.
    fn pane(&self, cx: &Context<Self>) -> AnyElement {
        match self.page {
            SettingsPage::Appearance => self.appearance_pane(cx),
            SettingsPage::Accounts => self.accounts_pane(cx),
            SettingsPage::Tracking => self.tracking_pane(cx),
            SettingsPage::Keybinds => keybinds_pane(cx),
            SettingsPage::Storage => self.storage_pane(cx),
            SettingsPage::Sync => self.sync_pane(cx),
            SettingsPage::About => about_pane(cx),
            SettingsPage::General => {
                general_pane(&self.start_page, &self.notifications, &self.popovers, cx)
            }
        }
    }

    /// The Tracking pane: the playback tracker's controls, writing the same
    /// `TrackerConfig` the chip's popover writes — one store, so the chip
    /// and this pane cannot drift apart.
    fn tracking_pane(&self, cx: &Context<Self>) -> AnyElement {
        let theme = *cx.theme();
        let config = self.tracker.read(cx).config().clone();

        // One reconfigure helper, the chip's own shape: read, change, write.
        let tracking_switch = Switch::new("settings-tracking-enabled", config.enabled)
            .name("Track playback")
            .on_click(move |_, _, cx| {
                Tracker::global(cx).update(cx, |tracker, cx| {
                    let mut config = tracker.config().clone();
                    config.enabled = !config.enabled;
                    tracker.set_config(config, cx);
                });
            });
        let vlc_switch = Switch::new("settings-tracking-vlc", config.vlc.enabled)
            .name("VLC")
            .on_click(move |_, _, cx| {
                Tracker::global(cx).update(cx, |tracker, cx| {
                    let mut config = tracker.config().clone();
                    config.vlc.enabled = !config.vlc.enabled;
                    tracker.set_config(config, cx);
                });
            });
        let mpv_switch = Switch::new("settings-tracking-mpv", config.mpv.enabled)
            .name("mpv")
            .on_click(move |_, _, cx| {
                Tracker::global(cx).update(cx, |tracker, cx| {
                    let mut config = tracker.config().clone();
                    config.mpv.enabled = !config.mpv.enabled;
                    tracker.set_config(config, cx);
                });
            });

        let save_players = Button::new("settings-tracking-save-players")
            .small()
            .outline()
            .label("Save players")
            .on_click(cx.listener(|this, _, _, cx| {
                // The chip's own commit semantics: a field that does not
                // parse keeps the stored value.
                let port = this.vlc_port.read(cx).text().trim().to_owned();
                let password = this.vlc_password.read(cx).text().to_owned();
                let socket = this.mpv_socket.read(cx).text().trim().to_owned();
                Tracker::global(cx).update(cx, |tracker, cx| {
                    let mut config = tracker.config().clone();
                    if let Ok(port) = port.parse() {
                        config.vlc.port = port;
                    }
                    config.vlc.password = password;
                    if !socket.is_empty() {
                        config.mpv.socket_path = socket;
                    }
                    tracker.set_config(config, cx);
                });
            }));

        let name = |text: &'static str| {
            div()
                .w(theme.metrics.control * 4.)
                .child(
                    Label::new(text)
                        .text_size(theme.text(Text::Small))
                        .text_color(theme.muted_foreground),
                )
                .into_any_element()
        };
        div()
            .flex()
            .flex_col()
            .children([
                section(
                    "Track playback",
                    vec![row(
                        vec![
                            name("Tracking"),
                            div()
                                .flex()
                                .flex_1()
                                .items_center()
                                .gap_2()
                                .child(tracking_switch)
                                .child(
                                    Label::new(
                                        "Detects what mpv or VLC is playing and updates the \
                                         episode automatically once you are near the end. Off \
                                         by default.",
                                    )
                                    .text_color(theme.muted_foreground),
                                )
                                .into_any_element(),
                        ],
                        cx,
                    )],
                    cx,
                ),
                section(
                    "Players",
                    vec![
                        row(
                            vec![
                                name("VLC"),
                                div()
                                    .flex()
                                    .flex_1()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(cx.theme().metrics.pad)
                                    .child(vlc_switch)
                                    .child(
                                        div()
                                            .w(theme.metrics.control * 3.)
                                            .child(Field::new(&self.vlc_port, cx).label("Port")),
                                    )
                                    .child(div().w(theme.metrics.control * 3.).child(
                                        Field::new(&self.vlc_password, cx).label("Password"),
                                    ))
                                    .child(save_players.into_any_element())
                                    .into_any_element(),
                            ],
                            cx,
                        ),
                        row(
                            vec![
                                name("mpv"),
                                div()
                                    .flex()
                                    .flex_1()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(cx.theme().metrics.pad)
                                    .child(mpv_switch)
                                    .child(div().w(theme.metrics.control * 6.).child(
                                        Field::new(&self.mpv_socket, cx).label("Socket path"),
                                    ))
                                    .into_any_element(),
                            ],
                            cx,
                        ),
                    ],
                    cx,
                ),
                section(
                    "Threshold",
                    vec![row(
                        vec![
                            name("Save at"),
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    Button::new("settings-tracking-threshold-down")
                                        .small()
                                        .ghost()
                                        .label("−")
                                        .on_click(|_, _, cx| {
                                            Tracker::global(cx).update(cx, |tracker, cx| {
                                                tracker.step_threshold(-(THRESHOLD_STEP as i32), cx)
                                            });
                                        }),
                                )
                                .child(Label::new(SharedString::from(format!(
                                    "{}%",
                                    config.threshold
                                ))))
                                .child(
                                    Button::new("settings-tracking-threshold-up")
                                        .small()
                                        .ghost()
                                        .label("+")
                                        .on_click(|_, _, cx| {
                                            Tracker::global(cx).update(cx, |tracker, cx| {
                                                tracker.step_threshold(THRESHOLD_STEP as i32, cx)
                                            });
                                        }),
                                )
                                .child(
                                    Label::new(SharedString::from(format!(
                                        "of the episode, in steps of {THRESHOLD_STEP}, \
                                         between 50% and 95%"
                                    )))
                                    .text_color(theme.muted_foreground),
                                )
                                .into_any_element(),
                        ],
                        cx,
                    )],
                    cx,
                ),
                // The tray: whether closing the window keeps the app
                // running, so tracking and notifications continue.
                section(
                    "Tray",
                    vec![
                        row(
                            vec![
                                name("Close to tray"),
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child({
                                        let on = self.tray.read(cx).close_to_tray();
                                        Switch::new("settings-tray-close", on)
                                            .name("Keep AniMoe running in the tray")
                                            .on_click(move |_, _, cx| {
                                                TraySettingStore::global(cx).update(
                                                    cx,
                                                    |store, cx| {
                                                        store.set_close_to_tray(!on, cx);
                                                    },
                                                );
                                            })
                                    })
                                    .child(
                                        Label::new("Keep AniMoe running in the tray")
                                            .text_size(theme.text(Text::Tiny))
                                            .text_color(theme.muted_foreground),
                                    )
                                    .into_any_element(),
                            ],
                            cx,
                        ),
                        row(
                            vec![
                                Label::new(
                                    "Closing the window keeps AniMoe running so playback \
                                     tracking and notifications continue. Only effective \
                                     while the desktop has a tray.",
                                )
                                .text_color(theme.muted_foreground)
                                .into_any_element(),
                            ],
                            cx,
                        ),
                    ],
                    cx,
                ),
            ])
            .into_any_element()
    }

    /// The Appearance pane, fully functional: the theme switch the title bar
    /// used to hold, the corner rounding and row size the look carries, the
    /// accent tint, the font family and custom font file loader, the text size
    /// the font-size shortcuts walk, and the motion controls the animations
    /// follow.
    fn appearance_pane(&self, cx: &Context<Self>) -> AnyElement {
        let theme = *cx.theme();
        let look = self.appearance.read(cx).look();
        let tint = self.appearance.read(cx).tint();
        let stillness = self.appearance.read(cx).stillness();
        let pace = self.appearance.read(cx).pace();

        // Font family: the bundled Inter default, then every installed family
        // filtered by the menu's search field. A saved family the system no
        // longer has is shown as the default it falls back to.
        let installed = installed_families(cx);
        let saved = self.fonts.read(cx).family().map(str::to_owned);
        let selected = saved
            .as_deref()
            .filter(|name| installed.iter().any(|family| family == name))
            .map(str::to_owned);
        let current_label = match selected.as_deref() {
            Some(family) => SharedString::from(family.to_owned()),
            None => SharedString::new_static("Inter (default)"),
        };
        let query = self.font_search.query(cx);
        let mut font_items: Vec<MenuItem> = Vec::new();
        if "Inter (default)".to_lowercase().contains(&query) {
            font_items.push(
                MenuItem::new("settings-font-family-default", "Inter (default)")
                    .checked(selected.is_none())
                    .on_click(|_, _, cx| {
                        FontStore::global(cx).update(cx, |store, cx| store.set_family(None, cx));
                    }),
            );
        }
        for family in &installed {
            if !family.to_lowercase().contains(&query) {
                continue;
            }
            let choice = family.clone();
            font_items.push(
                MenuItem::new(
                    SharedString::from(format!("settings-font-family-{family}")),
                    family.clone(),
                )
                .checked(selected.as_deref() == Some(family.as_str()))
                .on_click(move |_, _, cx| {
                    FontStore::global(cx)
                        .update(cx, |store, cx| store.set_family(Some(choice.clone()), cx));
                }),
            );
        }
        if font_items.is_empty() {
            font_items
                .push(MenuItem::new("settings-font-family-empty", "No matching fonts").disabled());
        }
        let font_menu = Menu::new("settings-font-family-menu")
            .search(self.font_search.clone())
            .scrollbar(self.font_scrollbar.clone())
            .w(Picker::WIDE)
            .max_h(theme.metrics.list_row * 8.)
            .items(font_items);
        let font_picker = Picker::new("settings-font-family", &self.popovers, current_label)
            .name("Font family")
            .width(Picker::WIDE)
            .menu(font_menu);
        let load_font = Button::new("settings-font-load")
            .small()
            .outline()
            .label("Load font file…")
            .tooltip("Register a .ttf, .otf or .ttc font file")
            .on_click(cx.listener(|this, _, _, cx| this.load_font_file(cx)));

        let appearance = self.appearance.clone();
        let theme_bar = TabBar::segmented(
            "settings-appearance-theme",
            ThemeKind::ALL.map(|kind| (kind, kind.label())),
            look.kind,
            move |kind, _, cx| {
                appearance.update(cx, |appearance, cx| appearance.set_kind(*kind, cx))
            },
        );
        let appearance = self.appearance.clone();
        let rounding_bar = TabBar::segmented(
            "settings-appearance-rounding",
            Rounding::ALL.map(|rounding| (rounding, rounding.label())),
            look.rounding,
            move |rounding, _, cx| {
                appearance.update(cx, |appearance, cx| appearance.set_rounding(*rounding, cx))
            },
        );
        let appearance = self.appearance.clone();
        let rows_bar = TabBar::segmented(
            "settings-appearance-rows",
            RowSize::ALL.map(|rows| (rows, rows.label())),
            look.rows,
            move |rows, _, cx| {
                appearance.update(cx, |appearance, cx| appearance.set_rows(*rows, cx))
            },
        );
        let appearance = self.appearance.clone();
        let tint_bar = TabBar::segmented(
            "settings-appearance-tint",
            Tint::ALL.map(|tint| (tint, tint.name())),
            tint,
            move |tint, _, cx| {
                appearance.update(cx, |appearance, cx| appearance.set_tint(*tint, cx))
            },
        );
        let appearance = self.appearance.clone();
        let stillness_bar = TabBar::segmented(
            "settings-appearance-stillness",
            Stillness::ALL.map(|stillness| (stillness, stillness.label())),
            stillness,
            move |stillness, _, cx| {
                appearance.update(cx, |appearance, cx| {
                    appearance.set_stillness(*stillness, cx)
                })
            },
        );
        let appearance = self.appearance.clone();
        let pace_bar = TabBar::segmented(
            "settings-appearance-pace",
            Pace::ALL.map(|pace| (pace, pace.label())),
            pace,
            move |pace, _, cx| {
                appearance.update(cx, |appearance, cx| appearance.set_pace(*pace, cx))
            },
        );
        let appearance = self.appearance.clone();
        let smaller = IconButton::new("settings-font-smaller", icons::path("icons/minus.svg"))
            .small()
            .tooltip("Smaller")
            .disabled(look.font <= ui::MIN_FONT)
            .on_click(move |_, _, cx| {
                appearance.update(cx, |appearance, cx| {
                    appearance.set_font(appearance.look().font - SCALE_STEP, cx)
                })
            });
        let appearance = self.appearance.clone();
        let larger = IconButton::new("settings-font-larger", icons::path("icons/plus.svg"))
            .small()
            .tooltip("Larger")
            .disabled(look.font >= ui::MAX_FONT)
            .on_click(move |_, _, cx| {
                appearance.update(cx, |appearance, cx| {
                    appearance.set_font(appearance.look().font + SCALE_STEP, cx)
                })
            });

        let name = |text: &'static str| {
            div()
                .w(theme.metrics.control * 4.)
                .child(
                    Label::new(text)
                        .text_size(theme.text(Text::Small))
                        .text_color(theme.muted_foreground),
                )
                .into_any_element()
        };
        div()
            .flex()
            .flex_col()
            .children([
                section(
                    "Look",
                    vec![
                        row(vec![name("Theme"), theme_bar.into_any_element()], cx),
                        row(vec![name("Corners"), rounding_bar.into_any_element()], cx),
                        row(vec![name("Rows"), rows_bar.into_any_element()], cx),
                        row(vec![name("Accent"), tint_bar.into_any_element()], cx),
                        row(
                            vec![
                                name("Font"),
                                font_picker.into_any_element(),
                                load_font.into_any_element(),
                            ],
                            cx,
                        ),
                        row(
                            vec![
                                name("Text size"),
                                smaller.into_any_element(),
                                div()
                                    .w(theme.metrics.control)
                                    .flex()
                                    .justify_center()
                                    .child(Label::new(SharedString::from(format!(
                                        "{:.0}",
                                        look.font
                                    ))))
                                    .into_any_element(),
                                larger.into_any_element(),
                            ],
                            cx,
                        ),
                    ],
                    cx,
                ),
                section(
                    "Motion",
                    vec![
                        row(
                            vec![name("Reduce motion"), stillness_bar.into_any_element()],
                            cx,
                        ),
                        row(vec![name("Pace"), pace_bar.into_any_element()], cx),
                    ],
                    cx,
                ),
            ])
            .into_any_element()
    }

    /// The Accounts pane: the account card, then the AniList options the
    /// API lets the user set. Each control saves on use.
    fn accounts_pane(&self, cx: &Context<Self>) -> AnyElement {
        let theme = *cx.theme();
        let Some(viewer) = self.viewer(cx) else {
            return vacancy_pane(SettingsPage::Accounts);
        };
        let saving = self.account.read(cx).is_saving();
        let adult_on = viewer.options.display_adult_content.unwrap_or(false);
        let airing_on = viewer.options.airing_notifications.unwrap_or(false);

        let card = row(
            vec![
                Avatar::new(viewer.user.avatar.large.clone())
                    .size(theme.metrics.control * 2.)
                    .into_any_element(),
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .child(Label::new(viewer.user.name.clone()))
                    .child(
                        Label::new(SharedString::from(viewer.user.site_url.clone()))
                            .text_size(theme.text(Text::Tiny))
                            .text_color(theme.muted_foreground),
                    )
                    .into_any_element(),
                div().flex_1().into_any_element(),
                Button::new("settings-accounts-profile")
                    .small()
                    .outline()
                    .label("Open profile")
                    .on_click(|_, _, cx| router::navigate(Destination::Profile("me".into()), cx))
                    .into_any_element(),
                {
                    let link = viewer.user.site_url.clone();
                    Button::new("settings-accounts-anilist")
                        .small()
                        .outline()
                        .label("AniList page")
                        .on_click(move |_, _, cx| cx.open_url(&link))
                        .into_any_element()
                },
                Button::new("settings-accounts-signout")
                    .small()
                    .outline()
                    .label("Sign out")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.confirm(Confirm::SignOut, window, cx);
                    }))
                    .into_any_element(),
            ],
            cx,
        );

        // Title language: the display order media titles follow.
        let chosen = viewer
            .options
            .title_language
            .unwrap_or(state::UserTitleLanguage::Romaji);
        let language_items = [
            (state::UserTitleLanguage::Romaji, "Romaji"),
            (state::UserTitleLanguage::English, "English"),
            (state::UserTitleLanguage::Native, "Native"),
        ]
        .into_iter()
        .map(|(language, label)| {
            MenuItem::new(
                SharedString::from(format!("settings-language-{}", language.wire_name())),
                label,
            )
            .checked(language == chosen)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.save_option(
                    UserOptionsPatch {
                        title_language: Some(language),
                        ..UserOptionsPatch::default()
                    },
                    cx,
                );
            }))
        })
        .collect::<Vec<_>>();
        let language_picker = Picker::plain(
            "settings-accounts-language",
            &self.popovers,
            language_label(chosen),
        )
        .name("Title language")
        .items(language_items)
        .disabled(saving);

        // Score format: how the library renders scores.
        let chosen_format = viewer
            .options
            .score_format
            .unwrap_or(state::ScoreFormat::Point100);
        let format_items = [
            (state::ScoreFormat::Point100, "100-point"),
            (state::ScoreFormat::Point10Decimal, "10-point decimal"),
            (state::ScoreFormat::Point10, "10-point"),
            (state::ScoreFormat::Point5, "5-point stars"),
            (state::ScoreFormat::Point3, "3-point smileys"),
        ]
        .into_iter()
        .map(|(format, label)| {
            MenuItem::new(
                SharedString::from(format!("settings-score-{}", format.wire_name())),
                label,
            )
            .checked(format == chosen_format)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.save_option(
                    UserOptionsPatch {
                        score_format: Some(format),
                        ..UserOptionsPatch::default()
                    },
                    cx,
                );
            }))
        })
        .collect::<Vec<_>>();
        let format_picker = Picker::plain(
            "settings-accounts-score-format",
            &self.popovers,
            score_format_label(chosen_format),
        )
        .name("Score format")
        .items(format_items)
        .disabled(saving);

        // The two toggles: display adult content, airing notifications.
        let account = self.account.clone();
        let adult = Switch::new("settings-accounts-adult", adult_on)
            .name("Display adult content")
            .disabled(saving)
            .on_click(move |_, _, cx| {
                account.update(cx, |store, cx| {
                    store.save(
                        UserOptionsPatch {
                            display_adult_content: Some(!adult_on),
                            ..UserOptionsPatch::default()
                        },
                        cx,
                    );
                })
            });
        let account = self.account.clone();
        let airing = Switch::new("settings-accounts-airing", airing_on)
            .name("Airing notifications")
            .disabled(saving)
            .on_click(move |_, _, cx| {
                account.update(cx, |store, cx| {
                    store.save(
                        UserOptionsPatch {
                            airing_notifications: Some(!airing_on),
                            ..UserOptionsPatch::default()
                        },
                        cx,
                    );
                })
            });

        // Timezone: an explicit save, since the API offers no way to clear
        // the timezone back to unset, so the field only sends a non-empty,
        // well-formed offset and leaves clearing alone.
        let timezone_save = {
            let timezone = self.timezone.clone();
            Button::new("settings-accounts-timezone-save")
                .small()
                .outline()
                .label("Save")
                .disabled(saving)
                .on_click(cx.listener(move |this, _, _, cx| {
                    let text = timezone.read(cx).text().trim().to_owned();
                    if text.is_empty() {
                        this.toasts.update(cx, |stack, cx| {
                            stack.push(
                                ToastRequest::new(
                                    "Enter an offset like -05:00 to set the timezone",
                                )
                                .icon(icons::path("icons/circle-alert.svg"))
                                .tint(cx.theme().status_warning),
                                cx,
                            );
                        });
                        return;
                    }
                    this.save_option(
                        UserOptionsPatch {
                            timezone: Some(text),
                            ..UserOptionsPatch::default()
                        },
                        cx,
                    );
                }))
        };

        let name = |text: &'static str| {
            div()
                .w(theme.metrics.control * 4.)
                .child(
                    Label::new(text)
                        .text_size(theme.text(Text::Small))
                        .text_color(theme.muted_foreground),
                )
                .into_any_element()
        };
        div()
            .flex()
            .flex_col()
            .children([
                section("Account", vec![card], cx),
                section(
                    "AniList options",
                    vec![
                        row(
                            vec![name("Title language"), language_picker.into_any_element()],
                            cx,
                        ),
                        row(
                            vec![name("Score format"), format_picker.into_any_element()],
                            cx,
                        ),
                        row(
                            vec![
                                name("Adult content"),
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(adult)
                                    .child(
                                        Label::new("Show 18+ media")
                                            .text_size(theme.text(Text::Tiny))
                                            .text_color(theme.muted_foreground),
                                    )
                                    .into_any_element(),
                            ],
                            cx,
                        ),
                        row(
                            vec![
                                name("Airing notices"),
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(airing)
                                    .child(
                                        Label::new("Notify when a watched show airs")
                                            .text_size(theme.text(Text::Tiny))
                                            .text_color(theme.muted_foreground),
                                    )
                                    .into_any_element(),
                            ],
                            cx,
                        ),
                        row(
                            vec![
                                name("Timezone"),
                                Field::new(&self.timezone, cx)
                                    .label("Offset")
                                    .note("AniList keeps -?HH:MM; it cannot be cleared once set")
                                    .into_any_element(),
                                timezone_save.into_any_element(),
                            ],
                            cx,
                        ),
                    ],
                    cx,
                ),
            ])
            .when(saving, |pane| {
                pane.child(
                    div()
                        .pt(theme.metrics.pad)
                        .child(
                            Label::new("Saving…")
                                .text_size(theme.text(Text::Tiny))
                                .text_color(theme.muted_foreground),
                        )
                        .into_any_element(),
                )
            })
            .into_any_element()
    }

    /// The Storage pane: the facts, and the one destructive action.
    fn storage_pane(&self, cx: &Context<Self>) -> AnyElement {
        let theme = *cx.theme();
        let folder = data_dir(cx);
        let facts = match &self.storage {
            StorageLoad::Ready(facts) => Some(*facts),
            StorageLoad::Idle | StorageLoad::Loading => None,
        };
        let waiting = || Label::new("Measuring…").text_color(theme.muted_foreground);
        let mut size_rows = vec![row(
            vec![
                Label::new("Databases").into_any_element(),
                match facts {
                    Some(facts) => Label::new(SharedString::from(format!(
                        "state {} + cache {}",
                        size_label(facts.state_db_bytes),
                        size_label(facts.cache_db_bytes),
                    )))
                    .into_any_element(),
                    None => waiting().into_any_element(),
                },
            ],
            cx,
        )];
        size_rows.push(row(
            vec![
                Label::new("Image cache").into_any_element(),
                match facts {
                    Some(facts) => Label::new(SharedString::from(format!(
                        "{} · {} file{}",
                        size_label(facts.image_cache_bytes),
                        facts.image_cache_files,
                        if facts.image_cache_files == 1 {
                            ""
                        } else {
                            "s"
                        }
                    )))
                    .into_any_element(),
                    None => waiting().into_any_element(),
                },
            ],
            cx,
        ));
        size_rows.push(row(
            vec![
                Button::new("settings-storage-refresh")
                    .small()
                    .outline()
                    .label("Measure again")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.measure_storage(cx);
                    }))
                    .into_any_element(),
                Button::new("settings-storage-clear")
                    .small()
                    .outline()
                    .label("Clear image cache")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.confirm(Confirm::ClearCache, window, cx);
                    }))
                    .into_any_element(),
            ],
            cx,
        ));

        div()
            .flex()
            .flex_col()
            .children([
                section(
                    "Where the app keeps its data",
                    vec![
                        row(
                            vec![
                                Label::new("Data folder").into_any_element(),
                                Label::new(SharedString::from(folder.display().to_string()))
                                    .text_color(theme.muted_foreground)
                                    .into_any_element(),
                            ],
                            cx,
                        ),
                        row(
                            vec![
                                Label::new("SQLite").into_any_element(),
                                Label::new(
                                    "state.sqlite (authoritative) + cache.sqlite (rebuildable)",
                                )
                                .text_color(theme.muted_foreground)
                                .into_any_element(),
                            ],
                            cx,
                        ),
                    ],
                    cx,
                ),
                section("Sizes", size_rows, cx),
            ])
            .into_any_element()
    }

    /// The Sync pane: what sync actually is.
    fn sync_pane(&self, cx: &Context<Self>) -> AnyElement {
        let theme = *cx.theme();
        section(
            "Sync",
            vec![
                row(
                    vec![
                        Label::new("Source of truth").into_any_element(),
                        Label::new(
                            "AniList holds every list; the app keeps no offline copy to \
                             merge, and every change is written to AniList as it happens.",
                        )
                        .text_color(theme.muted_foreground)
                        .into_any_element(),
                    ],
                    cx,
                ),
                row(
                    vec![
                        Label::new(
                            "Libraries load on sign-in and retry on reconnect. Reload a \
                             list from its page's header.",
                        )
                        .into_any_element(),
                    ],
                    cx,
                ),
            ],
            cx,
        )
        .into_any_element()
    }
}

/// Every installed font family, minus the text system's internal
/// dot-prefixed names, sorted alphabetically and deduped.
fn installed_families(cx: &App) -> Vec<String> {
    let mut families: Vec<String> = cx
        .text_system()
        .all_font_names()
        .into_iter()
        .filter(|name| !name.starts_with('.') && !name.trim().is_empty())
        .collect();
    families.sort_by_key(|name| name.to_lowercase());
    families.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    families
}

/// Whether the picked path names a font file this app can register.
fn is_font_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            matches!(
                extension.to_ascii_lowercase().as_str(),
                "ttf" | "otf" | "ttc"
            )
        })
}

/// Registers the font bytes with the text system and answers the family to
/// select: the one new family GPUI reports, or the family the font file's
/// name table declares when the face was already installed or the file holds
/// several.
fn register_font(cx: &mut App, bytes: Vec<u8>, parsed: Option<String>) -> Result<String, String> {
    let before = cx.text_system().all_font_names();
    cx.text_system()
        .add_fonts(vec![Cow::Owned(bytes)])
        .map_err(|error| format!("The font file could not be loaded: {error}"))?;
    let after = cx.text_system().all_font_names();
    let added: Vec<&String> = after
        .iter()
        .filter(|name| !name.starts_with('.') && !before.contains(*name))
        .collect();
    if added.len() == 1 {
        return Ok(added[0].clone());
    }
    if let Some(parsed) = parsed.as_deref() {
        if let Some(found) = after.iter().find(|name| name.eq_ignore_ascii_case(parsed)) {
            return Ok(found.clone());
        }
        if let Some(found) = added.iter().find(|name| name.eq_ignore_ascii_case(parsed)) {
            return Ok((*found).clone());
        }
    }
    if let Some(first) = added.first() {
        return Ok((*first).clone());
    }
    Err("The file did not add a font family.".to_owned())
}

/// The label of a title language, as the picker names it.
fn language_label(language: state::UserTitleLanguage) -> &'static str {
    match language {
        state::UserTitleLanguage::Romaji | state::UserTitleLanguage::RomajiStylised => "Romaji",
        state::UserTitleLanguage::English | state::UserTitleLanguage::EnglishStylised => "English",
        state::UserTitleLanguage::Native | state::UserTitleLanguage::NativeStylised => "Native",
        state::UserTitleLanguage::Unknown => "Romaji",
    }
}

/// The label of a score format, as the picker names it.
fn score_format_label(format: state::ScoreFormat) -> &'static str {
    match format {
        state::ScoreFormat::Point100 => "100-point",
        state::ScoreFormat::Point10Decimal => "10-point decimal",
        state::ScoreFormat::Point10 => "10-point",
        state::ScoreFormat::Point5 => "5-point stars",
        state::ScoreFormat::Point3 => "3-point smileys",
        state::ScoreFormat::Unknown => "100-point",
    }
}

/// The General pane: the one desktop preference the app has today — the
/// page it opens on — and nothing invented beyond it.
fn general_pane(
    store: &Entity<StartPageStore>,
    notifications: &Entity<Notifications>,
    popovers: &Popovers,
    cx: &Context<SettingsView>,
) -> AnyElement {
    let theme = *cx.theme();
    let current = store.read(cx).page();
    let items = StartPage::ALL
        .into_iter()
        .map(|page| {
            let store = store.clone();
            MenuItem::new(
                SharedString::from(format!("settings-start-{}", page.label())),
                page.label(),
            )
            .checked(page == current)
            .on_click(move |_, _, cx| {
                // A silent preference: it persists at once and speaks
                // through no toast.
                store.update(cx, |store, cx| store.set(page, cx));
            })
        })
        .collect::<Vec<_>>();
    let picker = Picker::plain("settings-general-start", popovers, current.label())
        .name("Start page")
        .items(items);

    let name = |text: &'static str| {
        div()
            .w(theme.metrics.control * 4.)
            .child(
                Label::new(text)
                    .text_size(theme.text(Text::Small))
                    .text_color(theme.muted_foreground),
            )
            .into_any_element()
    };
    div()
        .flex()
        .flex_col()
        .children([
            section(
                "Start-up",
                vec![
                    row(vec![name("Start page"), picker.into_any_element()], cx),
                    row(
                        vec![
                            Label::new("Applies the next time AniMoe starts.")
                                .text_color(theme.muted_foreground)
                                .into_any_element(),
                        ],
                        cx,
                    ),
                ],
                cx,
            ),
            // The desktop: whether AniList's notifications surface as
            // system notifications. The bell's badge counts either way.
            section(
                "Desktop",
                vec![
                    row(
                        vec![
                            name("Notifications"),
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child({
                                    let on = notifications.read(cx).prefs().desktop_popups;
                                    Switch::new("settings-general-desktop-popups", on)
                                        .name("Show desktop notifications")
                                        .on_click(move |_, _, cx| {
                                            Notifications::global(cx).update(cx, |store, cx| {
                                                store.set_prefs(
                                                    state::NotificationPrefs {
                                                        desktop_popups: !on,
                                                    },
                                                    cx,
                                                );
                                            });
                                        })
                                })
                                .child(
                                    Label::new("Show desktop notifications")
                                        .text_size(theme.text(Text::Tiny))
                                        .text_color(theme.muted_foreground),
                                )
                                .into_any_element(),
                        ],
                        cx,
                    ),
                    row(
                        vec![
                            Label::new(
                                "New AniList notifications appear as system notifications. \
                                 The badge updates either way.",
                            )
                            .text_color(theme.muted_foreground)
                            .into_any_element(),
                        ],
                        cx,
                    ),
                ],
                cx,
            ),
        ])
        .into_any_element()
}

/// The Keybinds pane: the real shortcut table, grouped by section, each
/// shortcut with its description and the keys it answers to now. The user's
/// own choices are not stored yet, so every shortcut shows its defaults,
/// and rebinding is a later feature.
fn keybinds_pane(cx: &Context<SettingsView>) -> AnyElement {
    let overrides = BTreeMap::new();
    let mut groups: Vec<AnyElement> = Vec::new();
    for group in Section::ALL {
        let listed: Vec<&Shortcut> = shortcuts()
            .iter()
            .filter(|shortcut| shortcut.section == group)
            .collect();
        if listed.is_empty() {
            continue;
        }
        let rows: Vec<AnyElement> = listed
            .iter()
            .flat_map(|shortcut| {
                let keys = shortcut.keys(&overrides);
                let label = div()
                    .flex_1()
                    .min_w_0()
                    .child(Label::new(shortcut.description))
                    .into_any_element();
                let keys = keys
                    .into_iter()
                    .map(|key| Kbd::new(key).into_any_element())
                    .collect::<Vec<_>>();
                vec![row(
                    vec![
                        label,
                        div().flex().gap_1().children(keys).into_any_element(),
                    ],
                    cx,
                )]
            })
            .collect();
        groups.push(section(group.title(), rows, cx));
    }
    div()
        .flex()
        .flex_col()
        .gap(cx.theme().metrics.pad)
        .child(
            Label::new("Rebinding comes later; these are the shortcuts as they are today.")
                .text_color(cx.theme().muted_foreground),
        )
        .children(groups)
        .into_any_element()
}

/// The About pane: the app's version, the data source and the upstream
/// credits — factual only.
fn about_pane(cx: &Context<SettingsView>) -> AnyElement {
    let theme = *cx.theme();
    let version = env!("CARGO_PKG_VERSION");
    let quiet = |text: SharedString| Label::new(text).text_color(theme.muted_foreground);
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .flex()
                .items_baseline()
                .gap_2()
                .child(Label::new(ui::APP_NAME))
                .child(Label::new(SharedString::from(format!("v{version}"))).eyebrow()),
        )
        .child(quiet(
            "Lists, activity and progress live on AniList — anilist.co".into(),
        ))
        .child(quiet(
            "Built with GPUI; the design system is ported from Sonora.".into(),
        ))
        .into_any_element()
}

/// The vacancy the later settings panes show: the section's own name, and
/// where it lands.
fn vacancy_pane(page: SettingsPage) -> AnyElement {
    div()
        .flex()
        .flex_1()
        .min_h_0()
        .items_center()
        .justify_center()
        .child(
            Vacancy::new(format!("{} lands in a later phase.", page.name()))
                .icon(page.icon())
                .spoken(SharedString::from(format!(
                    "settings-vacancy-{}",
                    page.id()
                ))),
        )
        .into_any_element()
}

/// A heading over a group of setting rows, in the showcase's voice.
fn section(name: &'static str, rows: Vec<AnyElement>, cx: &Context<SettingsView>) -> AnyElement {
    let theme = *cx.theme();
    div()
        .id(SharedString::from(format!("settings-pane-{name}")))
        .flex()
        .flex_col()
        .w_full()
        .min_w_0()
        .child(
            div()
                .flex()
                .items_center()
                .gap(theme.metrics.pad)
                .child(
                    Label::new(name)
                        .eyebrow()
                        .font_weight(gpui::FontWeight::MEDIUM),
                )
                .child(Separator::horizontal().flex_1()),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(theme.metrics.pad * 2.)
                .pt(theme.metrics.pad)
                .children(rows),
        )
        .into_any_element()
}

/// One setting row: the control and its name, wrapping when the pane is narrow.
fn row(items: Vec<AnyElement>, cx: &Context<SettingsView>) -> AnyElement {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(cx.theme().metrics.pad)
        .children(items)
        .into_any_element()
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        let page = Chrome::page(window, cx);
        let modal = self
            .confirm
            .is_some()
            .then(|| self.confirm_modal(window, cx));

        div()
            .id("settings")
            .role(Role::Main)
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .text_color(theme.foreground)
            .track_focus(&self.focus)
            .child(
                Scroller::new("settings", &self.scrollbar)
                    .size_full()
                    .fade_scrolled(theme.metrics.inset)
                    .fade_remaining(theme.metrics.inset)
                    .child(
                        div().flex().flex_col().items_center().w_full().child(
                            div()
                                .w(page)
                                .flex()
                                .flex_col()
                                .min_w_0()
                                .px(theme.metrics.inset)
                                .pt(theme.metrics.pad)
                                .pb(theme.metrics.pad * 3.)
                                .child(
                                    PageHeader::new("Settings")
                                        .detail("The app's look, keys and accounts."),
                                )
                                .child(self.rail(cx))
                                .child(div().h(theme.metrics.pad * 2.))
                                .child(self.pane(cx)),
                        ),
                    ),
            )
            .children(modal)
    }
}
