//! File binding, conflict detection and local draft durability.

pub mod draft;
mod handle;
pub mod history;
pub mod inspection;
pub mod listing;
pub mod save;
pub mod styles;

// Reflected IEEE CRC-32.
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = u32::MAX;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ if crc & 1 == 1 { 0xedb8_8320 } else { 0 };
        }
    }
    !crc
}
