mod app;
mod input;
mod ui;

use macroquad::prelude::*;

fn window_conf() -> Conf {
    Conf {
        window_title: "TGmuOS Native Prototype".to_owned(),
        window_width: 640,
        window_height: 480,
        high_dpi: false,
        fullscreen: false,
        sample_count: 1,
        window_resizable: false,
        ..Default::default()
    }
}

#[macroquad::main(window_conf)]
async fn main() {
    let mut app = app::App::new();

    loop {
        let frame_started = get_time();
        let input = input::read();

        app.update(input);
        ui::draw(&app);

        app.metrics
            .record(get_frame_time(), get_time() - frame_started);
        next_frame().await;
    }
}
