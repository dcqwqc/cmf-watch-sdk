#![no_std]

#[path = "../../openform-canvas/src/raster.rs"]
pub mod raster;

pub mod deck;
pub mod draw;
pub mod font;
pub mod packet;
pub mod pair;
pub mod port;
pub mod profile;
pub mod random;
pub mod seal;
pub mod tokens;

pub const WIDTH: i32 = 410;
pub const HEIGHT: i32 = 502;
pub const MAILBOX: usize = 240;
