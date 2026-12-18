//! A rotating wireframe cube drawn into a double-buffered RGB565 frame.
#![no_std]
#![no_main]

use cmf_wp2_app::{Api, BUTTON, DisplayError, Frame};
use cmf_wp2_ui::{
    Fb,
    color::{BLACK, WHITE},
    draw::line,
    motion::{Q14, cos, sin},
};

cmf_wp2_app::entry!(main);
// the direct display is the Watch Pro 2's only (docs/abi-1.4.md, "Watch models")
cmf_wp2_app::app_features!(0, cmf_wp2_app::MODEL_WP2);

const VERTICES: [(i32, i32, i32); 8] = [
    (-100, -100, -100),
    (100, -100, -100),
    (100, 100, -100),
    (-100, 100, -100),
    (-100, -100, 100),
    (100, -100, 100),
    (100, 100, 100),
    (-100, 100, 100),
];

const EDGES: [(usize, usize); 12] = [
    (0, 1),
    (1, 2),
    (2, 3),
    (3, 0),
    (4, 5),
    (5, 6),
    (6, 7),
    (7, 4),
    (0, 4),
    (1, 5),
    (2, 6),
    (3, 7),
];

fn draw_cube(frame: &mut Frame<'_>, time_ms: u32) {
    let pitch = time_ms.wrapping_mul(11) as u16;
    let yaw = time_ms.wrapping_mul(17) as u16;
    let (sin_pitch, cos_pitch) = (sin(pitch), cos(pitch));
    let (sin_yaw, cos_yaw) = (sin(yaw), cos(yaw));
    let center_x = frame.width() as i32 / 2;
    let center_y = frame.height() as i32 / 2;

    let points = VERTICES.map(|(x, y, z)| {
        // Rotate around X, then Y, and project through a camera 400 units away.
        let tilted_y = (y * cos_pitch - z * sin_pitch) / Q14;
        let tilted_z = (y * sin_pitch + z * cos_pitch) / Q14;
        let rotated_x = (x * cos_yaw + tilted_z * sin_yaw) / Q14;
        let rotated_z = (tilted_z * cos_yaw - x * sin_yaw) / Q14;
        let depth = 400 + rotated_z;
        (
            center_x + rotated_x * 340 / depth,
            center_y + tilted_y * 340 / depth,
        )
    });

    let pixels = frame.pixels();
    pixels.fill(BLACK.rgb565());
    let mut canvas = Fb::new(pixels);
    for (a, b) in EDGES {
        let (x0, y0) = points[a];
        let (x1, y1) = points[b];
        line(&mut canvas, x0, y0, x1, y1, 2, WHITE, BLACK);
    }
}

fn main(api: &'static Api) -> i32 {
    let mut timeout_ms = 0;
    let mut display = loop {
        if matches!(api.event(timeout_ms), Some(event) if event.kind == BUTTON) {
            return 0;
        }
        match api.display() {
            Ok(display) => break display,
            Err(DisplayError::Paused) => timeout_ms = 50,
            Err(DisplayError::Unsupported) => return -95,
            Err(_) => return -1,
        }
    };

    let start = api.now();
    loop {
        if matches!(api.event(timeout_ms), Some(event) if event.kind == BUTTON) {
            return 0;
        }
        let result = display.acquire().and_then(|mut frame| {
            draw_cube(&mut frame, api.now().wrapping_sub(start));
            frame.present()
        });
        timeout_ms = match result {
            Ok(()) => 0,
            Err(DisplayError::Paused) => 50,
            Err(_) => return -1,
        };
    }
}
