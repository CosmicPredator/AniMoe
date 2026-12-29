use std::rc::Rc;
use std::time::Duration;

use gpui::accesskit::Role;
use gpui::prelude::*;
use gpui::{App, ClickEvent, Context, Hsla, Render, SharedString, Window, div};
use ui::{ActiveTheme as _, Linger, Toast};

/// The toast width, in multiples of the window's font size.
const WIDTH: f32 = 26.;
/// How long a plain, done, info or warning toast stays up when the caller leaves it to the
/// stack, and how long a failed one gets.
const STAY: Duration = Duration::from_millis(4000);
const STAY_FAILED: Duration = Duration::from_millis(8000);

/// Whether a toast dismisses itself, and when.
#[derive(Clone, Copy, PartialEq)]
enum Dismiss {
    /// The caller left the choice to the stack: a loading toast stays, a failed one gets eight
    /// seconds and every other four.
    Default,
    /// Never auto-dismiss.
    Never,
    After(Duration),
}

type Answer = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// One toast the stack shows: what it says, how it looks, and what it offers.
#[derive(Clone)]
pub struct ToastRequest {
    message: SharedString,
    detail: Option<SharedString>,
    icon: Option<SharedString>,
    tint: Option<Hsla>,
    loading: bool,
    progress: Option<f32>,
    action: Option<(SharedString, Answer)>,
    cancel: Option<(SharedString, Answer)>,
    dismiss_after: Dismiss,
}

impl ToastRequest {
    pub fn new(message: impl Into<SharedString>) -> Self {
        Self {
            message: message.into(),
            detail: None,
            icon: None,
            tint: None,
            loading: false,
            progress: None,
            action: None,
            cancel: None,
            dismiss_after: Dismiss::Default,
        }
    }

    pub fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    pub fn icon(mut self, path: impl Into<SharedString>) -> Self {
        self.icon = Some(path.into());
        self
    }

    pub fn tint(mut self, color: Hsla) -> Self {
        self.tint = Some(color);
        self
    }

    /// A busy toast, which stays until something dismisses it.
    pub fn loading(mut self) -> Self {
        self.loading = true;
        self
    }

    /// A busy toast with a known share done. Implies loading.
    pub fn progress(mut self, done: f32) -> Self {
        self.loading = true;
        self.progress = Some(done);
        self
    }

    pub fn action(
        mut self,
        label: impl Into<SharedString>,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.action = Some((label.into(), Rc::new(handler)));
        self
    }

    pub fn cancel(
        mut self,
        label: impl Into<SharedString>,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.cancel = Some((label.into(), Rc::new(handler)));
        self
    }

    /// Never auto-dismiss.
    pub fn stays(mut self) -> Self {
        self.dismiss_after = Dismiss::Never;
        self
    }

    pub fn dismiss_after(mut self, span: Duration) -> Self {
        self.dismiss_after = Dismiss::After(span);
        self
    }
}

/// One toast on screen, kept until it is dismissed and fades out through [`Linger`].
struct Shown {
    id: u64,
    request: ToastRequest,
}

/// The toasts above the window's foot, piled bottom-centre with the newest in front. The root
/// draws the stack over the whole window, and [`ui::lingers`] fades each one out where it stood
/// once it is dismissed.
pub struct ToastStack {
    shown: Vec<Shown>,
    next: u64,
}

impl ToastStack {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let _ = cx;
        Self {
            shown: Vec::new(),
            next: 0,
        }
    }

    /// Shows a toast and answers its id, which `dismiss` takes. A toast that leaves the
    /// dismissal to the stack gets four seconds, eight when it failed, and stays up while it is
    /// loading.
    pub fn push(&mut self, request: ToastRequest, cx: &mut Context<Self>) -> u64 {
        let id = self.next;
        self.next += 1;
        let dismiss = self.dismiss_after(&request, cx);
        self.shown.push(Shown { id, request });
        if let Dismiss::After(span) = dismiss {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(span).await;
                this.update(cx, |this, cx| this.dismiss(id, cx)).ok();
            })
            .detach();
        }
        cx.notify();
        id
    }

    /// How long the toast stays up on its own, or whether it never does.
    fn dismiss_after(&self, request: &ToastRequest, cx: &App) -> Dismiss {
        match request.dismiss_after {
            Dismiss::After(span) => Dismiss::After(span),
            Dismiss::Never => Dismiss::Never,
            Dismiss::Default if request.loading => Dismiss::Never,
            Dismiss::Default if request.tint == Some(cx.theme().status_error) => {
                Dismiss::After(STAY_FAILED)
            }
            Dismiss::Default => Dismiss::After(STAY),
        }
    }

    pub fn dismiss(&mut self, id: u64, cx: &mut Context<Self>) {
        let before = self.shown.len();
        self.shown.retain(|shown| shown.id != id);
        if self.shown.len() != before {
            cx.notify();
        }
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        if self.shown.is_empty() {
            return;
        }
        self.shown.clear();
        cx.notify();
    }

    pub fn len(&self, cx: &App) -> usize {
        let _ = cx;
        self.shown.len()
    }

    /// Whether any toast is up, for callers that only draw a host when one shows.
    pub fn any(&self) -> bool {
        !self.shown.is_empty()
    }

    fn card(&self, shown: &Shown, cx: &Context<Self>) -> Toast {
        let request = &shown.request;
        let id = shown.id;
        let mut toast = Toast::new(("toast", id), request.message.clone());
        if let Some(detail) = request.detail.clone() {
            toast = toast.detail(detail);
        }
        if let Some(icon) = request.icon.clone() {
            toast = toast.icon(icon);
        }
        if let Some(tint) = request.tint {
            toast = toast.tint(tint);
        }
        if let Some(done) = request.progress {
            toast = toast.progress(done);
        } else if request.loading {
            toast = toast.loading();
        }
        if let Some((label, handler)) = request.action.clone() {
            toast = toast.action(label, move |event, window, cx| handler(event, window, cx));
        }
        if let Some((label, handler)) = request.cancel.clone() {
            toast = toast.cancel(label, move |event, window, cx| handler(event, window, cx));
        }
        toast.on_dismiss({
            let stack = cx.entity().downgrade();
            move |_, _, cx| {
                stack.update(cx, |this, cx| this.dismiss(id, cx)).ok();
            }
        })
    }
}

impl Render for ToastStack {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.shown.is_empty() {
            return div().into_any_element();
        }
        let theme = *cx.theme();
        let cards: Vec<Linger> = self
            .shown
            .iter()
            .map(|shown| Linger::new(("toast-lingering", shown.id), self.card(shown, cx)))
            .collect();
        div()
            .absolute()
            .bottom_0()
            .left_0()
            .right_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_end()
            .pb(theme.metrics.pad * 2.)
            .child(
                div()
                    .id("toast-stack")
                    .role(Role::Log)
                    .flex()
                    .flex_col()
                    .items_center()
                    .w(theme.font_size * WIDTH)
                    .max_w_full()
                    .children(cards),
            )
            .into_any_element()
    }
}
