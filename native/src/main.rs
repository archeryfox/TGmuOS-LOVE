mod app;
mod entities;
mod features;
mod shared;

use std::os::unix::process::CommandExt;
use std::time::{Duration, Instant};

fn main() {
    if let Err(error) = run() {
        shared::system::debug::log(format!("application startup/runtime failed: {error}"));
        eprintln!("{error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    if arguments.iter().any(|arg| arg == "--auth-cli") {
        return features::auth::api::cli::run();
    }
    let screenshot_path = arguments
        .windows(2)
        .find(|pair| pair[0] == "--screenshot")
        .map(|pair| pair[1].clone());
    let framebuffer = std::env::var("TG_FRAMEBUFFER_DEVICE").unwrap_or_else(|_| "/dev/fb0".into());
    let mut desktop = None;
    if screenshot_path.is_some() {
        shared::system::renderer::initialize_software()?;
    } else if let Err(framebuffer_error) = shared::system::renderer::initialize(&framebuffer) {
        let host_display =
            std::env::var_os("DISPLAY").is_some() || std::env::var_os("WAYLAND_DISPLAY").is_some();
        if std::env::var_os("TG_FRAMEBUFFER_DEVICE").is_some() || !host_display {
            return Err(framebuffer_error);
        }
        shared::system::renderer::initialize_software()?;
        desktop = Some(shared::system::desktop::Sdl::new()?);
    }
    let font = shared::system::renderer::load_ttf_font_from_bytes(include_bytes!(
        "../../fonts/AdwaitaSans-Regular.ttf"
    ))?;
    shared::system::renderer::set_default_font(font);
    let emoji_font = shared::system::renderer::load_ttf_font_from_bytes(include_bytes!(
        "../assets/NotoEmoji.ttf"
    ))
    .ok();

    let mut app = app::App::new();
    if let Some(path) = screenshot_path {
        app.update(app::Input::default());
        app::ui::draw(&mut app, emoji_font.as_ref());
        image::save_buffer(
            path,
            &shared::system::renderer::canvas_rgba(),
            640,
            480,
            image::ColorType::Rgba8,
        )
        .map_err(|error| error.to_string())?;
        return Ok(());
    }
    let mut previous_frame = Instant::now();

    loop {
        let frame_started = Instant::now();
        let mut input = shared::system::input::read();
        if let Some(window) = desktop.as_mut() {
            if !window.poll_input(&mut input) {
                break Ok(());
            }
        }
        app.update(input);
        if app.quit_requested {
            break Ok(());
        }
        if app.restart_requested {
            let executable = std::env::current_exe().map_err(|error| error.to_string())?;
            let arguments = std::env::args_os().skip(1).collect::<Vec<_>>();
            drop(app);
            let error = std::process::Command::new(executable)
                .args(arguments)
                .exec();
            return Err(format!("cannot restart application: {error}"));
        }
        app::ui::draw(&mut app, emoji_font.as_ref());
        shared::system::renderer::present()?;
        if let Some(window) = desktop.as_mut() {
            window.present(&mut shared::system::renderer::canvas_rgba())?;
        }

        app.metrics.record(
            previous_frame.elapsed().as_secs_f32(),
            frame_started.elapsed().as_secs_f64(),
        );
        previous_frame = Instant::now();
        let frame_budget = Duration::from_secs_f64(1.0 / f64::from(app.target_fps.max(1)));
        if let Some(remaining) = frame_budget.checked_sub(frame_started.elapsed()) {
            std::thread::sleep(remaining);
        }
    }
}
