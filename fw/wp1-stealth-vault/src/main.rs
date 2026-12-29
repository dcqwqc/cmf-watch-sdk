#![no_std]
#![no_main]

//! Stealth Vault + Live Phone Gallery for CMF Watch Pro 1 (`Wp1Api` 1.4/1.5).
//!
//! Zero stock firmware addresses, zero firmware flashing, zero haptics.
//! - Boots into proctor-proof `HardLock` minimalist dim clock (`#000000` background).
//! - Hold bottom-right >= 800 ms + swipe up right/center -> `Reading` (1-handed Desk Mode).
//! - Hold bottom-right >= 800 ms + swipe up top-left     -> `GalleryLive` (3x3 phone thumbs + zoom).
//! - Quick tap bottom-left in `HardLock`                 -> cycles 3 stealth dim presets (#38/#50/#78).
//! - Side button from `Reading` / `ArmedClock` / `GalleryLive` snaps instantly to `HardLock` clock
//!   and consumes the key; side button while already in `HardLock` exits cleanly to launcher.

#[path = "../../wp1-loader/src/api.rs"]
mod api;

use api::{
    AccelSample, Obj, TouchSample, Wp1Api, KEY_POWER_SHORT_UP, MSG_VIEW_DELETE, MSG_VIEW_KEY,
    MSG_VIEW_LAYOUT, STORE_MAX, TOUCH_DOWN, TOUCH_MOVE, TOUCH_UP,
};
use core::ffi::c_void;
use core::mem::size_of;
use core::panic::PanicInfo;
use core::ptr::null_mut;
use core::slice;
use wp1_stealth_core::{
    codec::{blit_pal4, draw_camo_clock, draw_micro_text, grey565, render_rle_card, render_stealth_clock, DimPreset},
    dsp::{DspConfig, Stk8321Dsp},
    fsm::{
        FsmAction, StealthFsm, StealthState, TouchEventKind, BODY_BOTTOM, BODY_TOP, BOT_LEFT_X0,
        BOT_LEFT_X1, BOT_RIGHT_X0, BOT_RIGHT_X1, BOT_Y0, BOT_Y1, EDGE_LEFT, EDGE_RIGHT, GRID_CELL,
        GRID_STRIDE, GRID_X0, GRID_Y0, SCREEN_H, SCREEN_W,
    },
    host_op,
    vault::{crc32_ieee, CardKind, VaultNav, VaultView, VAULT_MAX_BYTES},
    watch_out, encode_req_crop, encode_req_full, encode_req_pin, encode_req_thumbs, encode_watch_ack,
    parse_host_packet, GALLERY_KIND_FULL, GALLERY_KIND_THUMB, WIRE_MAGIC,
};

const TICK_MS: u32 = 10; // 100 Hz accel polling for crisp silent desk micro-taps
const POLL_EVERY_TICKS: u8 = 12; // ~120 ms BLE mailbox check
const RX_IMG_CAP: usize = 36 * 1024; // 36 KiB staging buffer for live PAL4 gallery/zoom tiles

#[derive(Copy, Clone, PartialEq, Eq)]
enum GalleryMode {
    Grid,
    Full,
}

#[repr(C)]
struct AppState {
    api: *const Wp1Api,
    back: Obj,
    canvas: Obj,
    pixels: *mut u16,
    timer: Obj,

    dsp: Stk8321Dsp,
    fsm: StealthFsm,
    nav: VaultNav,
    preset: DimPreset,

    // Wall clock (synced via OP_SET_TIME, ticks locally every 1000 ms)
    clock_hour: u8,
    clock_min: u8,
    clock_sec: u8,
    sec_accum_ms: u16,
    dim_dots_ticks: u16,
    pause_pulse_ticks: u16,

    // Persistent offline OFV1 vault (/NOR:/WP1Dnn.DAT)
    vault_buf: *mut u8,
    vault_cap: usize,
    vault_len: usize,
    // Incoming vault sync state
    rx_vault_active: bool,
    rx_vault_total: u32,
    rx_vault_crc: u32,

    // Live Gallery over 0x90A5
    gal_mode: GalleryMode,
    gal_page: u16,
    gal_slot_ids: [u32; 9],
    gal_slot_valid: [bool; 9],
    gal_active_id: u32,
    gal_zoom_q8: u16,
    gal_touch_down: bool,
    gal_down_x: i16,
    gal_down_y: i16,
    rx_img_buf: *mut u8,
    rx_img_active: bool,
    rx_img_kind: u8,
    rx_img_slot: u8,
    rx_img_item: u32,
    rx_img_w: u16,
    rx_img_h: u16,
    rx_img_scale: u8,
    rx_img_total: u32,

    // BLE mailbox state
    poll_div: u8,
    imu_stream_on: bool,
    imu_stream_div: u8,
    tx_seq: u16,
    inbox: [u8; api::MSG_IN_MAX as usize],
}

#[unsafe(no_mangle)]
#[unsafe(link_section = ".entry")]
pub extern "C" fn app_main(
    api_ptr: *const Wp1Api,
    root: Obj,
    msg_id: u8,
    msg_data: *mut u8,
    app_ctx: *mut *mut c_void,
) -> i32 {
    if api_ptr.is_null() || app_ctx.is_null() {
        return -22;
    }
    let api = unsafe { &*api_ptr };
    if api.magic != api::WP1_LOADER_MAGIC || api.abi_major != 1 || api.abi_minor < 4 {
        return -95;
    }
    match msg_id {
        MSG_VIEW_LAYOUT => unsafe { on_layout(api, root, app_ctx) },
        MSG_VIEW_DELETE => {
            unsafe { on_delete(api, app_ctx) };
            0
        }
        MSG_VIEW_KEY => unsafe { on_key(msg_data, app_ctx) },
        _ => 0,
    }
}

unsafe fn on_layout(api: &Wp1Api, root: Obj, app_ctx: *mut *mut c_void) -> i32 {
    let raw = (api.alloc)(size_of::<AppState>() as u32);
    if raw.is_null() {
        return -12;
    }
    let s = unsafe { &mut *(raw as *mut AppState) };
    s.api = api;
    s.dsp = Stk8321Dsp::new(DspConfig::default());
    s.fsm = StealthFsm::new();
    s.nav = VaultNav::new();
    s.preset = DimPreset::StealthLow;
    s.clock_hour = 12;
    s.clock_min = 0;
    s.gal_mode = GalleryMode::Grid;
    s.gal_zoom_q8 = 256;
    unsafe { *app_ctx = raw as *mut c_void };

    s.back = (api.panel_create)(root, 0, 0, SCREEN_W, SCREEN_H, 0x0000, 0);
    if s.back.is_null() {
        return -12;
    }
    s.canvas = (api.canvas_create)(s.back, 0, 0, SCREEN_W as u16, SCREEN_H as u16);
    s.pixels = (api.canvas_pixels)(s.canvas);
    if s.pixels.is_null() {
        return -12;
    }

    // Allocate offline vault buffer (prefer full 64 KiB STORE_MAX, fallback 32 KiB)
    let cap = VAULT_MAX_BYTES.min(STORE_MAX as usize);
    let mut vbuf = (api.alloc)(cap as u32);
    let mut vcap = cap;
    if vbuf.is_null() {
        vcap = 32 * 1024;
        vbuf = (api.alloc)(vcap as u32);
    }
    s.vault_buf = vbuf;
    s.vault_cap = if vbuf.is_null() { 0 } else { vcap };

    if !s.vault_buf.is_null() {
        let loaded = (api.store_load)(s.vault_buf, s.vault_cap as u32);
        if loaded > 0 {
            let slice_v = unsafe { slice::from_raw_parts(s.vault_buf, loaded as usize) };
            if VaultView::parse(slice_v).is_some() {
                s.vault_len = loaded as usize;
            }
        }
    }

    s.rx_img_buf = (api.alloc)(RX_IMG_CAP as u32);

    let rc = (api.touch_attach)(s.back, on_touch, raw as Obj);
    if rc != 0 {
        return rc;
    }

    redraw_clock(s, false);
    send_ready(s);
    s.timer = (api.timer_create)(on_tick, TICK_MS, raw as Obj);
    0
}

unsafe fn on_delete(api: &Wp1Api, app_ctx: *mut *mut c_void) {
    let st = unsafe { *app_ctx } as *mut AppState;
    if st.is_null() {
        return;
    }
    unsafe { *app_ctx = null_mut() };
    let s = unsafe { &mut *st };
    if !s.timer.is_null() {
        (api.timer_del)(s.timer);
    }
    if !s.canvas.is_null() {
        (api.canvas_destroy)(s.canvas);
    }
    if !s.vault_buf.is_null() {
        (api.free)(s.vault_buf);
    }
    if !s.rx_img_buf.is_null() {
        (api.free)(s.rx_img_buf);
    }
    (api.free)(st as *mut u8);
}

unsafe fn on_key(msg_data: *mut u8, app_ctx: *mut *mut c_void) -> i32 {
    if (msg_data as usize as u32) != KEY_POWER_SHORT_UP {
        return 0;
    }
    let st = unsafe { *app_ctx } as *mut AppState;
    if st.is_null() {
        return 0;
    }
    let s = unsafe { &mut *st };
    match s.fsm.on_side_button() {
        FsmAction::DrawClock => {
            redraw_clock(s, false);
            1 // Consumed: stay on boring dim clock face!
        }
        FsmAction::AllowExitToLauncher => 0,
        _ => 0,
    }
}

extern "C" fn on_touch(sample: *const TouchSample, user: Obj) {
    if sample.is_null() || user.is_null() {
        return;
    }
    let (s, t) = unsafe { (&mut *(user as *mut AppState), &*sample) };
    let kind = match t.state {
        TOUCH_DOWN => TouchEventKind::Down,
        TOUCH_MOVE => TouchEventKind::Move,
        TOUCH_UP | _ => TouchEventKind::Up,
    };

    if s.fsm.state == StealthState::GalleryLive {
        handle_gallery_touch(s, kind, t.x, t.y);
        return;
    }

    let act = s.fsm.on_touch(kind, t.x, t.y);
    apply_action(s, act);
}

extern "C" fn on_tick(timer: Obj) {
    if timer.is_null() {
        return;
    }
    let st = unsafe { *(timer as *const Obj).add(3) } as *mut AppState;
    if st.is_null() {
        return;
    }
    let s = unsafe { &mut *st };
    let api = unsafe { &*s.api };

    // 1. Local 1-second wall clock advance
    s.sec_accum_ms += TICK_MS as u16;
    if s.sec_accum_ms >= 1000 {
        s.sec_accum_ms -= 1000;
        s.clock_sec += 1;
        if s.clock_sec >= 60 {
            s.clock_sec = 0;
            s.clock_min += 1;
            if s.clock_min >= 60 {
                s.clock_min = 0;
                s.clock_hour = (s.clock_hour + 1) % 24;
            }
            if matches!(s.fsm.state, StealthState::HardLock | StealthState::ArmedClock) {
                redraw_clock(s, s.dim_dots_ticks > 0);
            } else if s.fsm.state == StealthState::Reading {
                redraw_reading(s, false);
            }
        }
    }

    if s.dim_dots_ticks > 0 {
        s.dim_dots_ticks -= 1;
        if s.dim_dots_ticks == 0 && s.fsm.state == StealthState::HardLock {
            redraw_clock(s, false);
        }
    }
    if s.pause_pulse_ticks > 0 {
        s.pause_pulse_ticks -= 1;
        if s.pause_pulse_ticks == 0 && s.fsm.state == StealthState::Reading {
            redraw_reading(s, false);
        }
    }

    // 2. Sample STK8321 accelerometer & run pure-integer Dual-Band DSP
    let mut acc = AccelSample { x: 0.0, y: 0.0, z: 1.0 };
    if (api.read_accel)(&mut acc) == 0 {
        if let Some(ev) = s.dsp.push_f32(acc.x, acc.y, acc.z, TICK_MS) {
            let act = s.fsm.on_gesture(ev);
            apply_action(s, act);
        }
        if s.imu_stream_on {
            s.imu_stream_div = s.imu_stream_div.wrapping_add(1);
            if s.imu_stream_div >= 5 {
                s.imu_stream_div = 0;
                send_imu_sample(s, acc);
            }
        }
    }

    let tick_act = s.fsm.tick_ms(TICK_MS, s.dsp.is_in_cone());
    apply_action(s, tick_act);

    // 3. Smooth auto-scroll on long vertical formula strips
    if s.fsm.state == StealthState::Reading {
        let scrolled = if let Some(v) = current_vault(s) {
            let mut nav = s.nav;
            let moved = nav.tick_autoscroll(&v, TICK_MS);
            s.nav = nav;
            moved
        } else {
            false
        };
        if scrolled {
            redraw_reading(s, false);
        }
    }

    // 4. Poll BLE mailbox (`0x90A5`) periodically
    s.poll_div += 1;
    if s.poll_div >= POLL_EVERY_TICKS {
        s.poll_div = 0;
        poll_mailbox(s);
    }
}

fn current_vault(s: &AppState) -> Option<VaultView<'_>> {
    if s.vault_buf.is_null() || s.vault_len == 0 {
        return None;
    }
    let raw = unsafe { slice::from_raw_parts(s.vault_buf, s.vault_len) };
    VaultView::parse(raw)
}

fn fb_mut(s: &mut AppState) -> &mut [u16] {
    unsafe { slice::from_raw_parts_mut(s.pixels, (SCREEN_W * SCREEN_H) as usize) }
}

fn next_seq(s: &mut AppState) -> u16 {
    s.tx_seq = s.tx_seq.wrapping_add(1);
    if s.tx_seq == 0 { s.tx_seq = 1; }
    s.tx_seq
}

fn send_stream(s: &mut AppState, pkt: &[u8]) {
    let api = unsafe { &*s.api };
    let _ = (api.msg_stream)(pkt.as_ptr(), pkt.len() as u32);
}

fn send_ready(s: &mut AppState) {
    let cards = current_vault(s).map(|v| v.card_count).unwrap_or(0);
    let mut pkt = [0u8; 60];
    let seq = next_seq(s);
    pkt[0] = WIRE_MAGIC;
    pkt[1] = watch_out::READY;
    pkt[2..4].copy_from_slice(&seq.to_le_bytes());
    pkt[4..6].copy_from_slice(&cards.to_le_bytes());
    pkt[6..10].copy_from_slice(&(s.vault_len as u32).to_le_bytes());
    send_stream(s, &pkt[..10]);
}

fn send_imu_sample(s: &mut AppState, acc: AccelSample) {
    let mut pkt = [0u8; 60];
    let seq = next_seq(s);
    let xq = (acc.x * 1024.0) as i16;
    let yq = (acc.y * 1024.0) as i16;
    let zq = (acc.z * 1024.0) as i16;
    let se = s.dsp.stationarity_energy().min(u16::MAX as u32) as u16;
    pkt[0] = WIRE_MAGIC;
    pkt[1] = watch_out::IMU_SAMPLE;
    pkt[2..4].copy_from_slice(&seq.to_le_bytes());
    pkt[4..6].copy_from_slice(&xq.to_le_bytes());
    pkt[6..8].copy_from_slice(&yq.to_le_bytes());
    pkt[8..10].copy_from_slice(&zq.to_le_bytes());
    pkt[10..12].copy_from_slice(&se.to_le_bytes());
    send_stream(s, &pkt[..12]);
}

fn apply_action(s: &mut AppState, act: FsmAction) {
    match act {
        FsmAction::None | FsmAction::AllowExitToLauncher => {}
        FsmAction::DrawClock => redraw_clock(s, false),
        FsmAction::CycleDimPreset => {
            s.preset = s.preset.next();
            s.dim_dots_ticks = 120; // Show 1..3 tiny dim dots for 1.2s then vanish
            redraw_clock(s, true);
        }
        FsmAction::CalibrateAndOpenReading => {
            s.dsp.calibrate_neutral_now();
            redraw_reading(s, false);
        }
        FsmAction::DrawCard => redraw_reading(s, false),
        FsmAction::NextCardOrTogglePause => {
            let toggled = {
                if let Some(v) = current_vault(s) {
                    let mut nav = s.nav;
                    let t = nav.on_single_tap(&v);
                    s.nav = nav;
                    t
                } else {
                    false
                }
            };
            if toggled {
                s.pause_pulse_ticks = 18;
            }
            redraw_reading(s, toggled);
        }
        FsmAction::PrevCard => {
            if let Some(v) = current_vault(s) {
                let mut nav = s.nav;
                nav.prev_card(&v);
                s.nav = nav;
            }
            redraw_reading(s, false);
        }
        FsmAction::NextDeck => {
            if let Some(v) = current_vault(s) {
                let mut nav = s.nav;
                nav.next_deck(&v);
                s.nav = nav;
            }
            redraw_reading(s, false);
        }
        FsmAction::OpenGallery => {
            s.gal_mode = GalleryMode::Grid;
            s.gal_zoom_q8 = 256;
            s.gal_slot_valid = [false; 9];
            redraw_gallery_chrome(s);
            let mut pkt = [0u8; 60];
            let seq = next_seq(s);
            let n = encode_req_thumbs(&mut pkt, seq, s.gal_page, 9);
            send_stream(s, &pkt[..n]);
        }
    }
}

fn redraw_clock(s: &mut AppState, show_dots: bool) {
    let (preset, h, m) = (s.preset, s.clock_hour, s.clock_min);
    render_stealth_clock(fb_mut(s), preset, h, m, show_dots);
    let api = unsafe { &*s.api };
    (api.canvas_flush)(s.canvas);
}

fn redraw_reading(s: &mut AppState, paused_pulse: bool) {
    let (preset, h, m) = (s.preset, s.clock_hour, s.clock_min);
    let mut rendered = false;
    if !s.vault_buf.is_null() && s.vault_len > 0 {
        let raw = unsafe { slice::from_raw_parts(s.vault_buf, s.vault_len) };
        if let Some(v) = VaultView::parse(raw) {
            if let Some((deck, card)) = s.nav.current(&v) {
                if let Some(blob) = v.card_blob(&card) {
                    let fb = unsafe { slice::from_raw_parts_mut(s.pixels, (SCREEN_W * SCREEN_H) as usize) };
                    match card.kind {
                        CardKind::Rle1Bit | CardKind::Rle2Bit => {
                            render_rle_card(
                                fb,
                                blob,
                                card.kind == CardKind::Rle2Bit,
                                s.nav.scroll_y,
                                preset,
                                h,
                                m,
                                s.nav.card_in_deck,
                                deck.card_count,
                                paused_pulse,
                            );
                        }
                        CardKind::Pal4 => {
                            fb.fill(0x0000);
                            let sc = if card.width <= 205 { 2 } else { 1 };
                            let dx = (SCREEN_W - (card.width as i32) * (sc as i32)) / 2;
                            let dy = (SCREEN_H - (card.height as i32) * (sc as i32)) / 2;
                            blit_pal4(fb, dx, dy, card.width, card.height, sc, blob);
                            let lut = preset.lut_rgb565();
                            draw_camo_clock(fb, lut[2], h, m);
                        }
                    }
                    rendered = true;
                }
            }
        }
    }
    if !rendered {
        // Built-in minimal empty-vault hint strictly inside corner-safe body band (x=78..332, y=74..428)
        let lut = preset.lut_rgb565();
        let fb = fb_mut(s);
        fb.fill(0x0000);
        draw_camo_clock(fb, lut[2], h, m);
        draw_micro_text(fb, 106, 176, 3, lut[3], b"VAULT EMPTY");
        draw_micro_text(fb, 94, 232, 2, lut[2], b"SYNC VIA STEALTH");
        draw_micro_text(fb, 94, 260, 2, lut[2], b"BRIDGE OR HOLD");
        draw_micro_text(fb, 94, 288, 2, lut[2], b"BOT-LEFT GALLERY");
    }
    let api = unsafe { &*s.api };
    (api.canvas_flush)(s.canvas);
}

fn draw_pill(fb: &mut [u16], x0: i32, y0: i32, x1: i32, y1: i32, bg: u16, fg: u16, text: &[u8]) {
    for y in y0..y1 {
        let row = (y as usize) * (SCREEN_W as usize);
        fb[row + x0 as usize..row + x1 as usize].fill(bg);
    }
    let tw = (text.len() as i32) * 12 - 2;
    let tx = x0 + ((x1 - x0) - tw) / 2;
    let ty = y0 + ((y1 - y0) - 14) / 2;
    draw_micro_text(fb, tx, ty, 2, fg, text);
}

fn redraw_gallery_chrome(s: &mut AppState) {
    let mode = s.gal_mode;
    let page = s.gal_page + 1;
    let fb = fb_mut(s);
    fb.fill(0x0000);
    let fg = grey565(200);
    let muted = grey565(96);
    let pill_bg = grey565(30);
    let border = grey565(42);
    if mode == GalleryMode::Grid {
        // Corner-safe top HUD strip (x = EDGE_LEFT..EDGE_RIGHT = 78..332, y = 26..56)
        draw_micro_text(fb, EDGE_LEFT + 4, 30, 2, fg, b"GALLERY");
        let mut ptxt = [b'P', b'0', b'0'];
        ptxt[1] = b'0' + ((page / 10) % 10) as u8;
        ptxt[2] = b'0' + (page % 10) as u8;
        draw_micro_text(fb, EDGE_RIGHT - 40, 30, 2, muted, &ptxt);

        // Corner-safe 3x3 thumbnail frames strictly inside BODY_TOP..BODY_BOTTOM (35..375, 81..421)
        for slot in 0..9i32 {
            let cx = GRID_X0 + (slot % 3) * GRID_STRIDE;
            let cy = GRID_Y0 + (slot / 3) * GRID_STRIDE;
            for x in cx..cx + GRID_CELL {
                fb[(cy as usize) * SCREEN_W as usize + x as usize] = border;
                fb[((cy + GRID_CELL - 1) as usize) * SCREEN_W as usize + x as usize] = border;
            }
            for y in cy..cy + GRID_CELL {
                fb[(y as usize) * SCREEN_W as usize + cx as usize] = border;
                fb[(y as usize) * SCREEN_W as usize + (cx + GRID_CELL - 1) as usize] = border;
            }
        }
        // Corner-safe bottom 2-pill pager bar (78..198 and 212..332, y = 436..474)
        draw_pill(fb, BOT_LEFT_X0, BOT_Y0, BOT_LEFT_X1, BOT_Y1, pill_bg, fg, b"PREV");
        draw_pill(fb, BOT_RIGHT_X0, BOT_Y0, BOT_RIGHT_X1, BOT_Y1, pill_bg, fg, b"NEXT");
    } else {
        // Corner-safe full-view top pills strictly inside EDGE_LEFT..EDGE_RIGHT
        draw_pill(fb, EDGE_LEFT, 24, EDGE_LEFT + 92, 58, pill_bg, fg, b"BACK");
        draw_pill(fb, EDGE_RIGHT - 82, 24, EDGE_RIGHT, 58, pill_bg, fg, b"PIN");
    }
    let api = unsafe { &*s.api };
    (api.canvas_flush)(s.canvas);
}

fn request_gallery_page(s: &mut AppState) {
    s.gal_slot_valid = [false; 9];
    redraw_gallery_chrome(s);
    let mut pkt = [0u8; 60];
    let seq = next_seq(s);
    let n = encode_req_thumbs(&mut pkt, seq, s.gal_page, 9);
    send_stream(s, &pkt[..n]);
}

fn handle_gallery_touch(s: &mut AppState, kind: TouchEventKind, x: i16, y: i16) {
    match kind {
        TouchEventKind::Down => {
            s.gal_touch_down = true;
            s.gal_down_x = x;
            s.gal_down_y = y;
        }
        TouchEventKind::Move => {}
        TouchEventKind::Up => {
            if !s.gal_touch_down {
                return;
            }
            s.gal_touch_down = false;
            let dx = x as i32 - s.gal_down_x as i32;
            let dy = y as i32 - s.gal_down_y as i32;

            if s.gal_mode == GalleryMode::Grid {
                // Swipe left/right OR tap corner-safe bottom PREV / NEXT pills
                if dx.abs() > 75 && dx.abs() > dy.abs() {
                    if dx < 0 {
                        s.gal_page = s.gal_page.saturating_add(1);
                    } else {
                        s.gal_page = s.gal_page.saturating_sub(1);
                    }
                    request_gallery_page(s);
                    return;
                }
                if (y as i32) >= BOT_Y0 - 8 {
                    if (x as i32) < 205 {
                        s.gal_page = s.gal_page.saturating_sub(1);
                    } else {
                        s.gal_page = s.gal_page.saturating_add(1);
                    }
                    request_gallery_page(s);
                    return;
                }
                // Tap a 3x3 thumbnail cell inside GRID_X0..GRID_X0+340, GRID_Y0..GRID_Y0+340
                let xi = x as i32;
                let yi = y as i32;
                if xi >= GRID_X0 && xi < GRID_X0 + 3 * GRID_STRIDE && yi >= GRID_Y0 && yi < GRID_Y0 + 3 * GRID_STRIDE {
                    let col = ((xi - GRID_X0) / GRID_STRIDE).clamp(0, 2);
                    let row = ((yi - GRID_Y0) / GRID_STRIDE).clamp(0, 2);
                    let slot = (row * 3 + col) as usize;
                    if s.gal_slot_valid[slot] {
                        s.gal_active_id = s.gal_slot_ids[slot];
                        s.gal_mode = GalleryMode::Full;
                        s.gal_zoom_q8 = 256;
                        redraw_gallery_chrome(s);
                        let mut pkt = [0u8; 60];
                        let seq = next_seq(s);
                        let n = encode_req_full(&mut pkt, seq, s.gal_active_id);
                        send_stream(s, &pkt[..n]);
                    } else {
                        // Tapping an empty cell retries thumbnail fetch immediately
                        request_gallery_page(s);
                    }
                }
            } else {
                // Corner-safe top-left BACK pill -> grid
                if (y as i32) < BODY_TOP && (x as i32) < 205 {
                    s.gal_mode = GalleryMode::Grid;
                    s.gal_zoom_q8 = 256;
                    request_gallery_page(s);
                    return;
                }
                // Corner-safe top-right PIN pill -> request host to pin photo into Offline Vault
                if (y as i32) < BODY_TOP && (x as i32) >= 205 {
                    let mut pkt = [0u8; 60];
                    let seq = next_seq(s);
                    let n = encode_req_pin(&mut pkt, seq, s.gal_active_id);
                    send_stream(s, &pkt[..n]);
                    return;
                }
                // Tap image body -> cycle 1x -> 2x -> 4x -> 1x server-side crop-box zoom
                s.gal_zoom_q8 = match s.gal_zoom_q8 {
                    256 => 512,  // 2.0x
                    512 => 1024, // 4.0x
                    _ => 256,    // reset to 1.0x
                };
                let mut pkt = [0u8; 60];
                let seq = next_seq(s);
                let n = if s.gal_zoom_q8 == 256 {
                    encode_req_full(&mut pkt, seq, s.gal_active_id)
                } else {
                    let cx_q16 = (((x.max(0) as u32) * 65535) / (SCREEN_W as u32)).min(65535) as u16;
                    let cy_q16 = ((((y as i32 - BODY_TOP).clamp(0, BODY_BOTTOM - BODY_TOP) as u32) * 65535)
                        / ((BODY_BOTTOM - BODY_TOP) as u32))
                        .min(65535) as u16;
                    encode_req_crop(&mut pkt, seq, s.gal_active_id, cx_q16, cy_q16, s.gal_zoom_q8)
                };
                send_stream(s, &pkt[..n]);
            }
        }
    }
}

fn poll_mailbox(s: &mut AppState) {
    let api = unsafe { &*s.api };
    let n = (api.msg_poll)(s.inbox.as_mut_ptr(), s.inbox.len() as u32);
    if n <= 0 {
        return;
    }
    let raw = &s.inbox[..n as usize];
    let Some((hdr, pl)) = parse_host_packet(raw) else {
        return;
    };

    let mut status: u8 = 0;
    match hdr.op {
        host_op::PING => {}
        host_op::SET_TIME if pl.len() >= 3 => {
            s.clock_hour = pl[0] % 24;
            s.clock_min = pl[1] % 60;
            s.clock_sec = pl[2] % 60;
            if matches!(s.fsm.state, StealthState::HardLock | StealthState::ArmedClock) {
                redraw_clock(s, false);
            } else if s.fsm.state == StealthState::Reading {
                redraw_reading(s, false);
            } else if s.fsm.state == StealthState::GalleryLive && s.gal_mode == GalleryMode::Grid && !s.gal_slot_valid[0] {
                let mut pkt = [0u8; 60];
                let seq = next_seq(s);
                let n = encode_req_thumbs(&mut pkt, seq, s.gal_page, 9);
                send_stream(s, &pkt[..n]);
            }
        }
        host_op::VAULT_BEGIN if pl.len() >= 8 => {
            let total = u32::from_le_bytes([pl[0], pl[1], pl[2], pl[3]]);
            let crc = u32::from_le_bytes([pl[4], pl[5], pl[6], pl[7]]);
            if !s.vault_buf.is_null() && (total as usize) <= s.vault_cap && total >= 16 {
                s.rx_vault_active = true;
                s.rx_vault_total = total;
                s.rx_vault_crc = crc;
            } else {
                status = 2; // too large
            }
        }
        host_op::VAULT_CHUNK if pl.len() >= 4 => {
            if s.rx_vault_active && !s.vault_buf.is_null() {
                let off = u32::from_le_bytes([pl[0], pl[1], pl[2], pl[3]]) as usize;
                let data = &pl[4..];
                if off + data.len() <= s.rx_vault_total as usize && off + data.len() <= s.vault_cap {
                    unsafe {
                        core::ptr::copy_nonoverlapping(data.as_ptr(), s.vault_buf.add(off), data.len());
                    }
                } else {
                    status = 3;
                }
            } else {
                status = 1;
            }
        }
        host_op::VAULT_COMMIT => {
            if s.rx_vault_active && !s.vault_buf.is_null() {
                s.rx_vault_active = false;
                let total = s.rx_vault_total as usize;
                let buf = unsafe { slice::from_raw_parts(s.vault_buf, total) };
                if crc32_ieee(buf) == s.rx_vault_crc && VaultView::parse(buf).is_some() {
                    s.vault_len = total;
                    // Persist atomically to /NOR:/WP1Dnn.DAT so vault survives phone off & reboots!
                    let _ = (api.store_save)(s.vault_buf, total as u32);
                    if let Some(v) = VaultView::parse(buf) {
                        let mut nav = s.nav;
                        nav.clamp_to(&v);
                        s.nav = nav;
                    }
                    if s.fsm.state == StealthState::Reading {
                        redraw_reading(s, false);
                    }
                } else {
                    status = 4; // bad crc/format
                }
            } else {
                status = 1;
            }
        }
        host_op::GALLERY_BEGIN if pl.len() >= 15 => {
            let kind = pl[0];
            let slot = pl[1];
            let item = u32::from_le_bytes([pl[2], pl[3], pl[4], pl[5]]);
            let w = u16::from_le_bytes([pl[6], pl[7]]);
            let h = u16::from_le_bytes([pl[8], pl[9]]);
            let scale = pl[10];
            let total = u32::from_le_bytes([pl[11], pl[12], pl[13], pl[14]]);
            if !s.rx_img_buf.is_null() && (total as usize) <= RX_IMG_CAP {
                s.rx_img_active = true;
                s.rx_img_kind = kind;
                s.rx_img_slot = slot;
                s.rx_img_item = item;
                s.rx_img_w = w;
                s.rx_img_h = h;
                s.rx_img_scale = scale;
                s.rx_img_total = total;
            } else {
                status = 2;
            }
        }
        host_op::GALLERY_CHUNK if pl.len() >= 4 => {
            if s.rx_img_active && !s.rx_img_buf.is_null() {
                let off = u32::from_le_bytes([pl[0], pl[1], pl[2], pl[3]]) as usize;
                let data = &pl[4..];
                if off + data.len() <= s.rx_img_total as usize && off + data.len() <= RX_IMG_CAP {
                    unsafe {
                        core::ptr::copy_nonoverlapping(data.as_ptr(), s.rx_img_buf.add(off), data.len());
                    }
                } else {
                    status = 3;
                }
            } else {
                status = 1;
            }
        }
        host_op::GALLERY_COMMIT => {
            if s.rx_img_active && !s.rx_img_buf.is_null() {
                s.rx_img_active = false;
                if s.fsm.state == StealthState::GalleryLive {
                    let blob = unsafe { slice::from_raw_parts(s.rx_img_buf, s.rx_img_total as usize) };
                    let fb = unsafe { slice::from_raw_parts_mut(s.pixels, (SCREEN_W * SCREEN_H) as usize) };
                    if s.rx_img_kind == GALLERY_KIND_THUMB && s.rx_img_slot < 9 && s.gal_mode == GalleryMode::Grid {
                        let slot = s.rx_img_slot as usize;
                        s.gal_slot_ids[slot] = s.rx_img_item;
                        s.gal_slot_valid[slot] = true;
                        let cx = GRID_X0 + ((slot % 3) as i32) * GRID_STRIDE;
                        let cy = GRID_Y0 + ((slot / 3) as i32) * GRID_STRIDE;
                        blit_pal4(fb, cx, cy, s.rx_img_w, s.rx_img_h, s.rx_img_scale, blob);
                        (api.canvas_flush_area)(s.canvas, cx, cy, GRID_CELL, GRID_CELL);
                    } else if s.rx_img_kind == GALLERY_KIND_FULL && s.gal_mode == GalleryMode::Full {
                        fb.fill(0x0000);
                        let sc = if s.rx_img_scale >= 2 { 2i32 } else { 1i32 };
                        let dx = (SCREEN_W - (s.rx_img_w as i32) * sc) / 2;
                        let dy = BODY_TOP + ((BODY_BOTTOM - BODY_TOP) - (s.rx_img_h as i32) * sc) / 2;
                        blit_pal4(fb, dx, dy, s.rx_img_w, s.rx_img_h, s.rx_img_scale, blob);
                        let fg = grey565(200);
                        let pill_bg = grey565(30);
                        draw_pill(fb, EDGE_LEFT, 24, EDGE_LEFT + 92, 58, pill_bg, fg, b"BACK");
                        draw_pill(fb, EDGE_RIGHT - 82, 24, EDGE_RIGHT, 58, pill_bg, fg, b"PIN");
                        (api.canvas_flush)(s.canvas);
                    }
                }
            }
        }
        host_op::IMU_STREAM if !pl.is_empty() => {
            s.imu_stream_on = pl[0] != 0;
        }
        _ => {
            status = 0xFF;
        }
    }

    let mut ack = [0u8; 60];
    let seq = next_seq(s);
    let n = encode_watch_ack(&mut ack, seq, hdr.seq, status);
    send_stream(s, &ack[..n]);
}

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    loop {}
}
