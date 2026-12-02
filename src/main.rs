#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod chassis;
mod devices;
mod devices_ui;
mod freeze;
mod hardware;
mod monitor;
mod store;
mod theme;
mod updater;
mod visuals;

use app::TaskscopeApp;
use eframe::egui;
use std::sync::Arc;

/// Procedural 64x64 crisp geometric pulse/activity icon.
fn generate_app_icon() -> egui::IconData {
    let size = 64usize;
    let mut rgba = vec![0u8; size * size * 4];
    let bars: [usize; 6] = [14, 28, 42, 22, 36, 18];

    for y in 0..size {
        for x in 0..size {
            let idx = (y * size + x) * 4;
            let in_box = x >= 4 && x < 60 && y >= 4 && y < 60;
            if !in_box {
                continue;
            }
            let is_border = x == 4 || x == 59 || y == 4 || y == 59;
            let mut v = 10u8;
            if is_border {
                v = 235;
            } else if x >= 11 && x < 53 && y >= 10 && y < 54 {
                let rel_x = x - 11;
                let col = rel_x / 7;
                let lx = rel_x % 7;
                if col < 6 && lx <= 4 {
                    let h = bars[col];
                    if 54 - y <= h {
                        v = 248;
                    }
                }
            }
            rgba[idx] = v;
            rgba[idx + 1] = v;
            rgba[idx + 2] = v;
            rgba[idx + 3] = 255;
        }
    }

    egui::IconData {
        rgba,
        width: size as u32,
        height: size as u32,
    }
}

fn main() -> eframe::Result<()> {
    updater::cleanup_old_binary();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("TASKSCOPE")
            .with_decorations(false)
            .with_inner_size([1340.0, 840.0])
            .with_min_inner_size([1020.0, 660.0])
            .with_icon(Arc::new(generate_app_icon())),
        ..Default::default()
    };

    eframe::run_native(
        "TASKSCOPE",
        options,
        Box::new(|cc| {
            let gl_renderer = cc.gl.as_ref().map(|gl| unsafe {
                use eframe::glow::HasContext;
                gl.get_parameter_string(eframe::glow::RENDERER)
            });
            Ok(Box::new(TaskscopeApp::new(cc, gl_renderer)))
        }),
    )
}
