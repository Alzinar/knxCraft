// Without this, Windows opens a console window next to the app.
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::path::PathBuf;

use eframe::egui::ViewportBuilder;
use knx_app::App;

/// `knxcraft [project.knxproj]`
fn main() -> eframe::Result {
    let project = std::env::args_os().nth(1).map(PathBuf::from);
    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_title("KnxCraft")
            .with_inner_size([1360.0, 820.0])
            .with_min_inner_size([700.0, 400.0]),
        #[cfg(target_os = "macos")]
        event_loop_builder: Some(Box::new(|builder| {
            // "Quit" in the default menu ends the app without a question, even
            // if there are changes that are not saved. The app has its own.
            use winit::platform::macos::EventLoopBuilderExtMacOS;
            builder.with_default_menu(false);
        })),
        ..Default::default()
    };
    eframe::run_native(
        "KnxCraft",
        options,
        Box::new(|context| {
            let mut app = App::restored(context.storage);
            if let Some(project) = project {
                app.open_project(&context.egui_ctx, project, None);
            }
            Ok(Box::new(app))
        }),
    )
}
