//! Views: the window's shell, chrome and screens. Screens compose [`ui`]
//! components; the shell and the chrome are rewritten from Sonora's
//! architecture with the music surface stripped out.

mod chrome;
mod root;
mod screens;
mod shared;
mod shells;
mod startup;

pub use chrome::ToastStack;
pub use root::Root;
pub use screens::character::CharacterView;
pub use screens::library::LibraryView;
pub use screens::media::{MediaTab, MediaView, VaLanguage};
pub use screens::review::ReviewView;
pub use screens::showcase::ShowcaseView;
pub use screens::staff::StaffView;
pub use shared::appearance::Appearance;
pub use startup::start_destination;
