// Without this, Windows opens a console window next to the app.
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::path::PathBuf;
use std::sync::Arc;

use eframe::egui::ViewportBuilder;
use knx_app::App;

/// `knxcraft [project.knxproj]`
fn main() -> eframe::Result {
    let project = std::env::args_os().nth(1).map(PathBuf::from);
    let viewport = ViewportBuilder::default()
        .with_title("KnxCraft")
        .with_inner_size([1360.0, 820.0])
        .with_min_inner_size([700.0, 400.0]);
    // The app draws the title bar itself, below the buttons of the window.
    #[cfg(target_os = "macos")]
    let viewport = viewport
        .with_fullsize_content_view(true)
        .with_titlebar_shown(false)
        .with_title_shown(false);
    let options = eframe::NativeOptions {
        viewport,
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
            app.use_window(&context.egui_ctx);
            app.find_interfaces_with(Arc::new(|report| {
                // Without a network, the list stays empty.
                let _ = knx_ip::search(report);
            }));
            if let Some(project) = project {
                app.open_project(&context.egui_ctx, project, None);
            }
            Ok(Box::new(app))
        }),
    )
}
