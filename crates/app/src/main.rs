// A desktop GUI app should never open a console window when launched from
// Explorer on Windows.
#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

fn main() -> anyhow::Result<()> {
    let data_dir = app::default_data_dir()?;
    app::run(gpui_platform::application(), data_dir)
}
