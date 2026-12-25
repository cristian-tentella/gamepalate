#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod font;
mod format;
mod new_version;
mod progress;
mod ring;
mod screen;
mod sideways;
mod smooth;
#[cfg(feature = "studio")]
mod studio;
#[cfg(feature = "studio")]
mod studio_data;
#[cfg(feature = "studio")]
mod studio_gallery;
#[cfg(feature = "studio")]
mod studio_pictures;
#[cfg(feature = "studio")]
mod studio_states;
mod style;
mod video;
mod window_icon;

use gamepalate_app::{log::start_log, setup::saved_gui_settings};
use iced::{Pixels, Settings};

use crate::app::{App, window_settings};

#[cfg_attr(feature = "studio", allow(unreachable_code))]
fn main() -> anyhow::Result<()> {
    #[cfg(feature = "studio")]
    let pictures = match studio_pictures::Command::read(std::env::args().skip(1))? {
        studio_pictures::Command::Tools => None,
        studio_pictures::Command::States => {
            studio_pictures::print_states();
            return Ok(());
        }
        studio_pictures::Command::Pictures(request) => Some(request),
    };
    // First of all: from here on every folder is in the temporary one of the session
    #[cfg(feature = "studio")]
    let session = studio_data::Session::start()?;
    let _ = start_log();
    if style::picks_tiny_skia(std::env::var("ICED_BACKEND").ok().as_deref()) {
        style::drop_shadows();
    }
    tracing::info!("gamepalate {} started", env!("CARGO_PKG_VERSION"));
    #[cfg(feature = "studio")]
    return studio::run(session, pictures);

    let gui = saved_gui_settings();
    let saved = gui.window;
    let check = gui.check_for_new_versions;

    iced::application(move || App::new(saved, check), App::update, App::view)
        .title("gamepalate")
        .theme(App::theme)
        .subscription(App::subscription)
        .window(window_settings(saved))
        .settings(Settings {
            fonts: vec![
                font::REGULAR_BYTES.into(),
                font::SEMIBOLD_BYTES.into(),
                font::BOLD_BYTES.into(),
                font::ICONS_BYTES.into(),
            ],
            default_font: font::REGULAR,
            default_text_size: Pixels(14.0),
            ..Settings::default()
        })
        .run()
        .inspect_err(|error| tracing::error!("the window stopped: {error}"))?;

    Ok(())
}
