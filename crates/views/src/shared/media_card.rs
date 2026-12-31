//! The media card: an anime poster or a manga cover card, built from the design system's
//! card shape with the media-shaped extras a library page needs.

use std::rc::Rc;

use gpui::accesskit::Role;
use gpui::prelude::*;
use gpui::{
    AnyElement, App, ClickEvent, ElementId, Hsla, IntoElement, MouseButton, MouseDownEvent, Pixels,
    RenderOnce, SharedString, Window, div, img, linear_color_stop, linear_gradient, px, relative,
    svg,
};
use router::MediaKind;
use ui::{
    ActiveTheme as _, Artwork, Badge, Glowing as _, IconButton, POSTER_RATIO, PRESS_SCALE_CARD,
    Pressing as _, Skeleton, Text, Theme, tabular,
};

use crate::shared::status::{Status, StatusChip};

type Open = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;
type Menu = Rc<dyn Fn(&MouseDownEvent, &mut Window, &mut App)>;

/// The title's line height, as a share of its text size, pinned so a grid row built
/// with [`tile_height`] matches the rendered card exactly.
const TITLE_LEADING: f32 = 1.25;

/// The height of the title's single line.
fn title_line(theme: &Theme) -> Pixels {
    theme.text(Text::Small) * TITLE_LEADING
}

/// The height of the progress pill under the title.
fn pill_height(theme: &Theme) -> Pixels {
    theme.metrics.control_small
}

/// The circular increment control at the end of a progress readout: a `+`
/// button that steps one further, or a non-interactive check once a known total
/// is met.
pub(crate) type Step = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// The diameter of the progress row's circular step control.
fn step_side(theme: &Theme) -> Pixels {
    pill_height(theme) - theme.metrics.pad / 2.
}

/// Renders the ghost icon control shared by the card progress row and the table
/// progress cell: a check glyph once complete, a `+` button while a step handler
/// is supplied, and nothing otherwise.
pub(crate) fn step_control(
    id: impl Into<ElementId>,
    theme: &Theme,
    complete: bool,
    on_step: Option<Step>,
) -> Option<AnyElement> {
    step_control_sized(id, theme, complete, on_step, step_side(theme))
}

/// [`step_control`] at a caller-chosen diameter, for the compact Home strip whose
/// narrower card shares the row with the progress text.
pub(crate) fn step_control_sized(
    id: impl Into<ElementId>,
    theme: &Theme,
    complete: bool,
    on_step: Option<Step>,
    side: Pixels,
) -> Option<AnyElement> {
    if complete {
        let icon = (side - theme.metrics.pad / 2.).min(theme.metrics.pad * 2.);
        return Some(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(side)
                .child(
                    svg()
                        .path(icons::path("icons/circle-check.svg"))
                        .size(icon)
                        .text_color(theme.status_success),
                )
                .into_any_element(),
        );
    }
    let step = on_step?;
    Some(
        IconButton::new(id, icons::path("icons/plus.svg"))
            .small()
            .size(side)
            .rounded_full()
            .px(px(0.))
            .tint(theme.muted_foreground)
            .name("One more")
            .on_click(move |event, window, cx| step(event, window, cx))
            .into_any_element(),
    )
}

/// The height of the text and pill block under the cover.
fn text_block_height(theme: &Theme) -> Pixels {
    theme.metrics.pad / 3. * 2. + title_line(theme) + theme.metrics.pad / 4. + pill_height(theme)
}

/// The height of the poster image inside the card's side inset, at `width`.
fn poster_height(width: Pixels, pad: Pixels) -> Pixels {
    (width - pad) * POSTER_RATIO
}

/// How tall a card at `width` renders: the poster over it and the text block under
/// it (title plus progress pill). A grid of such cards gives every row exactly this
/// height, so the virtualised deck's rows line up with the painted tiles.
pub(crate) fn tile_height(width: gpui::Pixels, window: &Window, cx: &App) -> gpui::Pixels {
    let theme = cx.theme();
    let pad = theme.metrics.pad;
    let poster = pad / 2. + poster_height(width, pad);
    ui::snapped(poster + text_block_height(theme), window)
}

/// An anime poster card or a manga cover card. The poster stands `POSTER_RATIO` tall over its
/// width, the title sits under it, and the progress pill stands under the title. Hovering lights
/// the card and pressing shrinks it in place; opening it is the card's click, the pill's step
/// button counts one more without opening it, and a right click offers the card's menu.
#[derive(IntoElement)]
pub(crate) struct MediaCard {
    id: ElementId,
    kind: MediaKind,
    title: SharedString,
    cover: Option<SharedString>,
    eyebrow: Option<SharedString>,
    detail: Option<SharedString>,
    status: Option<Status>,
    progress: Option<(u32, Option<u32>)>,
    badge: Option<SharedString>,
    rank: Option<usize>,
    hint: Option<SharedString>,
    width: Option<Pixels>,
    loading: bool,
    selected: bool,
    on_open: Option<Open>,
    on_menu: Option<Menu>,
    on_step: Option<Open>,
}

impl MediaCard {
    #[track_caller]
    pub fn new(id: impl Into<ElementId>, kind: MediaKind, title: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            kind,
            title: title.into(),
            cover: None,
            eyebrow: None,
            detail: None,
            status: None,
            progress: None,
            badge: None,
            rank: None,
            hint: None,
            width: None,
            loading: false,
            selected: false,
            on_open: None,
            on_menu: None,
            on_step: None,
        }
    }

    #[track_caller]
    pub fn anime(id: impl Into<ElementId>, title: impl Into<SharedString>) -> Self {
        Self::new(id, MediaKind::Anime, title)
    }

    #[track_caller]
    pub fn manga(id: impl Into<ElementId>, title: impl Into<SharedString>) -> Self {
        Self::new(id, MediaKind::Manga, title)
    }

    /// The poster or cover's address, or `None` while the media has no image yet, which the
    /// fallback glyph stands in for.
    pub fn cover(mut self, cover: Option<impl Into<SharedString>>) -> Self {
        self.cover = cover.map(|cover| cover.into());
        self
    }

    /// The format and length under the title, like "TV · 28 episodes".
    pub fn eyebrow(mut self, eyebrow: impl Into<SharedString>) -> Self {
        self.eyebrow = Some(eyebrow.into());
        self
    }

    /// The score and year, under the eyebrow.
    pub fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    /// Shows a status chip under the title.
    pub fn status(mut self, status: Status) -> Self {
        self.status = Some(status);
        self
    }

    /// Draws the progress pill under the title with the count the media is up to.
    /// `total` known and non-zero counts against it as a ratio; an unknown or zero
    /// total says the bare count in words.
    pub fn progress(mut self, done: u32, total: Option<u32>) -> Self {
        self.progress = Some((done, total));
        self
    }

    /// An airing badge over the poster's top corner.
    pub fn badge(mut self, text: impl Into<SharedString>) -> Self {
        self.badge = Some(text.into());
        self
    }

    /// A prominent ranked-position marker (`#1`, `#2`, …) over the poster's
    /// top-left corner, the Trending shelf's countdown-style tab.
    pub fn rank(mut self, rank: usize) -> Self {
        self.rank = Some(rank);
        self
    }

    /// The hover quick-status overlay's text over the poster's foot.
    pub fn hint(mut self, text: impl Into<SharedString>) -> Self {
        self.hint = Some(text.into());
        self
    }

    pub fn width(mut self, width: gpui::Pixels) -> Self {
        self.width = Some(width);
        self
    }

    /// How wide a card stands when the caller leaves it to the theme.
    pub fn width_default(cx: &App) -> gpui::Pixels {
        cx.theme().metrics.poster
    }

    /// A skeleton card, for a grid waiting on its data.
    pub fn loading(mut self) -> Self {
        self.loading = true;
        self
    }

    /// The card the user has picked, in a selection.
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn on_open(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_open = Some(Rc::new(handler));
        self
    }

    /// A right click on the card, which the caller answers with a `Popup`.
    pub fn on_menu(
        mut self,
        handler: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_menu = Some(Rc::new(handler));
        self
    }

    /// The progress pill's step button, which counts one more without opening the card.
    pub fn on_step(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_step = Some(Rc::new(handler));
        self
    }

    /// The glyph that stands in while the media has no image, per kind.
    fn fallback(&self) -> &'static str {
        match self.kind {
            MediaKind::Anime => "icons/tv.svg",
            MediaKind::Manga => "icons/library-big.svg",
        }
    }

    /// The words the progress pill counts with when the total is unknown, so
    /// it says the bare count.
    fn progress_count_text(&self, done: u32) -> SharedString {
        match self.kind {
            MediaKind::Anime => SharedString::from(format!("{done} episodes")),
            MediaKind::Manga => SharedString::from(format!("{done} chapters")),
        }
    }
}

impl RenderOnce for MediaCard {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = *cx.theme();
        let width = self.width.unwrap_or_else(|| Self::width_default(cx));
        let pad = theme.metrics.pad;
        let cover_h = poster_height(width, pad);

        if self.loading {
            return div()
                .id(self.id)
                .w(width)
                .flex()
                .flex_col()
                .flex_none()
                .child(
                    div()
                        .w_full()
                        .px(pad / 2.)
                        .pt(pad / 2.)
                        .child(Skeleton::new().w_full().h(cover_h)),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .w_full()
                        .px(pad / 2.)
                        .py(pad / 3.)
                        .gap(pad / 4.)
                        .child(Skeleton::new().w_full().h(title_line(&theme)))
                        .child(
                            Skeleton::new()
                                .w_full()
                                .h(pill_height(&theme))
                                .rounded_full(),
                        ),
                )
                .into_any_element();
        }

        let id = self.id.clone();
        let title = self.title.clone();
        let label = self.title.clone();
        let opened = self.on_open.clone();
        let menued = self.on_menu.clone();
        let touch = ui::compact(window);
        let hint = self.hint.clone();
        let highlighted = hint.is_some();
        let mut about = Vec::new();
        if let Some(status) = &self.status {
            about.push(status.name().to_string());
        }
        if let Some(eyebrow) = &self.eyebrow {
            about.push(eyebrow.to_string());
        }
        if let Some(detail) = &self.detail {
            about.push(detail.to_string());
        }
        let about = about.join(", ");

        let poster = div()
            .relative()
            .w_full()
            .h(cover_h)
            .rounded(theme.radius)
            .overflow_hidden()
            .child(
                Artwork::new(self.cover.clone())
                    .id((id.clone(), "artwork"))
                    .poster()
                    .fallback(icons::path(self.fallback()))
                    .corner_radius(theme.radius)
                    .w_full()
                    .h_full(),
            )
            .when_some(self.badge.clone(), |poster, badge| {
                poster.child(
                    div()
                        .absolute()
                        .top(pad / 2.)
                        .right(pad / 2.)
                        .child(Badge::text(badge)),
                )
            })
            .when_some(self.rank, |poster, rank| {
                // A Netflix-style gradient rank mark riding the cover's
                // bottom-left: a dark scrim grounds it over the artwork and
                // the pre-rendered gradient numeral (gold, silver and bronze
                // for the top three, cool silver after) wears a thick dark
                // outline so it reads over any cover.
                let shade = Hsla {
                    a: 0.9,
                    ..theme.overlay
                };
                let rank_h = theme.text(Text::Display) * 1.9;
                poster
                    .child(
                        div()
                            .absolute()
                            .left_0()
                            .right_0()
                            .bottom_0()
                            .h(cover_h * 0.52)
                            .bg(linear_gradient(
                                180.,
                                linear_color_stop(shade.opacity(0.), 0.),
                                linear_color_stop(shade, 1.),
                            )),
                    )
                    .child(
                        div().absolute().left(pad / 2.).bottom(pad / 2.).child(
                            img(SharedString::from(format!("icons/rank/{rank}.svg")))
                                .w(rank_h)
                                .h(rank_h),
                        ),
                    )
            })
            // The hover quick-status overlay stands as the poster's last child, and shows
            // on cards that have no progress to count.
            .when(highlighted, |poster| {
                poster.child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .px(pad / 2.)
                        .pb(pad / 3.)
                        .when_else(
                            touch,
                            |overlay| overlay.opacity(1.),
                            |overlay| {
                                overlay
                                    .opacity(0.)
                                    .group_hover("media-card", |overlay| overlay.opacity(1.))
                            },
                        )
                        .bg(theme.overlay)
                        .text_size(theme.text(Text::Tiny))
                        .text_color(theme.overlay_foreground)
                        .child(
                            div()
                                .h(theme.metrics.control_small)
                                .truncate()
                                .child(hint.unwrap_or_default()),
                        ),
                )
            });

        let pill = self.progress.map(|(done, total)| {
            let known = total.filter(|total| *total > 0);
            let counted = match known {
                Some(total) => SharedString::from(format!("{done} / {total}")),
                None => self.progress_count_text(done),
            };
            let complete = known.is_some_and(|total| done >= total);
            let step = self.on_step.clone();
            let mut progress = div()
                .flex()
                .items_center()
                .w_full()
                .h(pill_height(&theme))
                .gap(pad / 4.)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_features(tabular())
                        .text_size(theme.text(Text::Tiny))
                        .text_color(theme.muted_foreground)
                        .child(counted),
                );
            if let Some(control) = step_control((id.clone(), "step"), &theme, complete, step) {
                progress = progress.child(control);
            }
            progress
        });

        let text_block = div()
            .flex()
            .flex_col()
            .w_full()
            .px(pad / 2.)
            .py(pad / 3.)
            .gap(pad / 4.)
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(theme.text(Text::Small))
                    .line_height(relative(TITLE_LEADING))
                    .text_color(theme.foreground)
                    .child(title),
            )
            .when_some(self.status, |block, status| {
                block.child(StatusChip::new(status).small())
            })
            .when_some(pill, |block, pill| block.child(pill));

        div()
            .id(id.clone())
            .relative()
            .role(Role::Button)
            .aria_label(label)
            .when(!about.is_empty(), |card| card.aria_description(about))
            .group("media-card")
            .w(width)
            .flex()
            .flex_col()
            .flex_none()
            .rounded(theme.radius)
            // The hover light fades back out over the dim span once the pointer leaves, and a
            // press shrinks the card in place without moving what lies under it.
            .glow(theme.table_hover, window, cx)
            .when(opened.is_some(), |card| card.cursor_pointer())
            .when_some(opened, |card, opened| {
                card.on_click(move |event, window, cx| opened(event, window, cx))
            })
            .when_some(menued.clone(), |card, menued| {
                card.on_mouse_down(gpui::MouseButton::Right, move |event, window, cx| {
                    menued(event, window, cx)
                })
            })
            .pressing(&id, PRESS_SCALE_CARD, window, cx)
            .when(touch && menued.is_some(), |card| {
                let menued = menued.clone().expect("checked above");
                card.child(
                    div()
                        .absolute()
                        .top(pad / 2.)
                        .left(pad / 2.)
                        .occlude()
                        .child(
                            IconButton::new(
                                (id.clone(), "menu"),
                                icons::path("icons/ellipsis.svg"),
                            )
                            .small()
                            .name("More")
                            .tooltip("More")
                            .on_click(move |event, window, cx| {
                                cx.stop_propagation();
                                let down = MouseDownEvent {
                                    button: MouseButton::Left,
                                    position: event.position(),
                                    modifiers: event.modifiers(),
                                    click_count: 1,
                                    first_mouse: false,
                                };
                                menued(&down, window, cx);
                            }),
                        ),
                )
            })
            .child(div().w_full().px(pad / 2.).pt(pad / 2.).child(poster))
            .child(text_block)
            .when(self.selected, |card| {
                // The selection ring is drawn over the card, so picking one never shifts
                // its content by the width of a border.
                card.child(
                    div()
                        .absolute()
                        .inset_0()
                        .rounded(theme.radius)
                        .border_1()
                        .border_color(theme.selection),
                )
            })
            .into_any_element()
    }
}
