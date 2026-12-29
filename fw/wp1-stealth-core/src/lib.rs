#![cfg_attr(not(test), no_std)]

//! Hardware-agnostic `no_std` core for WP1 Stealth Vault & Live Gallery.
//!
//! Wire protocol over `wp1-stub` mailbox `0x90A5` (240 B host->watch, 60 B watch->host `msg_stream`):
//!
//! Host -> Watch (`MAGIC = 0x56` `'V'`, `u16 seq`, `u8 op`, payload):
//! - `OP_PING (0x01)`                          -> replies `OUT_ACK`
//! - `OP_SET_TIME (0x02, hh:u8, mm:u8, ss:u8)` -> updates stealth & camo clock
//! - `OP_VAULT_BEGIN (0x10, total_len:u32, crc32:u32)`
//! - `OP_VAULT_CHUNK (0x11, offset:u32, data[])`
//! - `OP_VAULT_COMMIT (0x12)`                  -> verifies CRC32 + saves `/NOR:/WP1Dnn.DAT`
//! - `OP_GALLERY_BEGIN (0x20, kind:u8, slot_or_zoom:u8, item_id:u32, w:u16, h:u16, scale:u8, total_len:u32)`
//!   (`kind`: 1 = 3x3 thumb slot `0..8`, 2 = full/crop view)
//! - `OP_GALLERY_CHUNK (0x21, offset:u32, data[])`
//! - `OP_GALLERY_COMMIT (0x22)`                -> blits received PAL4 image onto canvas
//! - `OP_IMU_STREAM (0x30, enable:u8)`         -> toggles live accel stream over `0x90A5` for threshold tuning
//!
//! Watch -> Host (`msg_stream`, `<= 60 B`: `MAGIC = 0x56`, `u8 kind`, `u16 seq`, body):
//! - `OUT_ACK (0x01, host_seq:u16, status:u8)`
//! - `OUT_READY (0x02, vault_cards:u16, vault_bytes:u32)`
//! - `OUT_REQ_THUMBS (0x10, page:u16, count:u8)`
//! - `OUT_REQ_FULL (0x11, item_id:u32)`
//! - `OUT_REQ_CROP (0x12, item_id:u32, cx_q16:u16, cy_q16:u16, zoom_q8:u16)`
//! - `OUT_REQ_PIN (0x13, item_id:u32)`
//! - `OUT_IMU_SAMPLE (0x20, x_q10:i16, y_q10:i16, z_q10:i16, stat_e:u16)`

pub mod codec;
pub mod dsp;
pub mod fsm;
pub mod vault;

pub const WIRE_MAGIC: u8 = 0x56; // 'V'

pub mod host_op {
    pub const PING: u8 = 0x01;
    pub const SET_TIME: u8 = 0x02;
    pub const VAULT_BEGIN: u8 = 0x10;
    pub const VAULT_CHUNK: u8 = 0x11;
    pub const VAULT_COMMIT: u8 = 0x12;
    pub const GALLERY_BEGIN: u8 = 0x20;
    pub const GALLERY_CHUNK: u8 = 0x21;
    pub const GALLERY_COMMIT: u8 = 0x22;
    pub const IMU_STREAM: u8 = 0x30;
}

pub mod watch_out {
    pub const ACK: u8 = 0x01;
    pub const READY: u8 = 0x02;
    pub const REQ_THUMBS: u8 = 0x10;
    pub const REQ_FULL: u8 = 0x11;
    pub const REQ_CROP: u8 = 0x12;
    pub const REQ_PIN: u8 = 0x13;
    pub const IMU_SAMPLE: u8 = 0x20;
}

pub const GALLERY_KIND_THUMB: u8 = 1;
pub const GALLERY_KIND_FULL: u8 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HostHeader {
    pub seq: u16,
    pub op: u8,
}

pub fn parse_host_packet(raw: &[u8]) -> Option<(HostHeader, &[u8])> {
    if raw.len() < 4 || raw[0] != WIRE_MAGIC {
        return None;
    }
    let seq = u16::from_le_bytes([raw[1], raw[2]]);
    let op = raw[3];
    Some((HostHeader { seq, op }, &raw[4..]))
}

pub fn encode_watch_ack(out: &mut [u8; 60], seq: u16, host_seq: u16, status: u8) -> usize {
    out[0] = WIRE_MAGIC;
    out[1] = watch_out::ACK;
    out[2..4].copy_from_slice(&seq.to_le_bytes());
    out[4..6].copy_from_slice(&host_seq.to_le_bytes());
    out[6] = status;
    7
}

pub fn encode_req_thumbs(out: &mut [u8; 60], seq: u16, page: u16, count: u8) -> usize {
    out[0] = WIRE_MAGIC;
    out[1] = watch_out::REQ_THUMBS;
    out[2..4].copy_from_slice(&seq.to_le_bytes());
    out[4..6].copy_from_slice(&page.to_le_bytes());
    out[6] = count;
    7
}

pub fn encode_req_full(out: &mut [u8; 60], seq: u16, item_id: u32) -> usize {
    out[0] = WIRE_MAGIC;
    out[1] = watch_out::REQ_FULL;
    out[2..4].copy_from_slice(&seq.to_le_bytes());
    out[4..8].copy_from_slice(&item_id.to_le_bytes());
    8
}

pub fn encode_req_crop(
    out: &mut [u8; 60],
    seq: u16,
    item_id: u32,
    cx_q16: u16,
    cy_q16: u16,
    zoom_q8: u16,
) -> usize {
    out[0] = WIRE_MAGIC;
    out[1] = watch_out::REQ_CROP;
    out[2..4].copy_from_slice(&seq.to_le_bytes());
    out[4..8].copy_from_slice(&item_id.to_le_bytes());
    out[8..10].copy_from_slice(&cx_q16.to_le_bytes());
    out[10..12].copy_from_slice(&cy_q16.to_le_bytes());
    out[12..14].copy_from_slice(&zoom_q8.to_le_bytes());
    14
}

pub fn encode_req_pin(out: &mut [u8; 60], seq: u16, item_id: u32) -> usize {
    out[0] = WIRE_MAGIC;
    out[1] = watch_out::REQ_PIN;
    out[2..4].copy_from_slice(&seq.to_le_bytes());
    out[4..8].copy_from_slice(&item_id.to_le_bytes());
    8
}
