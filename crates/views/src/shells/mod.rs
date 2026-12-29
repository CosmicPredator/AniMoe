pub(crate) mod tracker_chip;
pub(crate) mod workspace;

pub(crate) use tracker_chip::TrackerChip;
pub(crate) use workspace::Workspace;

use gpui::KeyContext;

/// The key context a shell sets on its root, built from the bare name. A shell renders every
/// frame an animation in it runs, and parsing the name each time would copy it every frame.
pub(crate) fn shell_context(name: &'static str) -> KeyContext {
    let mut context = KeyContext::default();
    context.add(name);
    context
}
