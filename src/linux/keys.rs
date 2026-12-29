// SPDX-License-Identifier: BUSL-1.1
//! Which of Linux's keys a USB usage is, and which keys type a character.

use std::collections::HashMap;
use std::fs::File;
use std::os::fd::AsRawFd;

/// Linux's key for each usage of USB's keyboard page from `0x04`, letter A, to `0x73`, F24; 0 where it has
/// none.
const FROM_A: [u16; 112] = [
    30, 48, 46, 32, 18, 33, 34, 35, 23, 36, 37, 38, 50, 49, 24, 25, 16, 19, 31, 20, 22, 47, 17, 45,
    21, 44, // A to Z
    2, 3, 4, 5, 6, 7, 8, 9, 10, 11, // 1 to 0
    28, 1, 14, 15, 57, 12, 13, 26, 27, 43, 43, 39, 40, 41, 51, 52, 53,
    58, // Enter to Caps Lock
    59, 60, 61, 62, 63, 64, 65, 66, 67, 68, 87, 88, // F1 to F12
    99, 70, 119, 110, 102, 104, 111, 107, 109, 106, 105, 108, 103, // Print Screen to Up
    69, 98, 55, 74, 78, 96, 79, 80, 81, 75, 76, 77, 71, 72, 73, 82, 83, // the keypad
    86, 127, 116, 117, // the key beside left Shift, Menu, Power, the keypad's =
    183, 184, 185, 186, 187, 188, 189, 190, 191, 192, 193, 194, // F13 to F24
];

/// From `0xE0`: left Control, Shift, Alt and Super, and then the right ones.
const HELD: [u16; 8] = [29, 42, 56, 125, 97, 54, 100, 126];

const SHIFT: u16 = 42;
const ALT_GR: u16 = 100;

/// Linux's key for a usage of USB's keyboard page.
pub fn key(usage: u64) -> Option<u16> {
    let usage = usize::try_from(usage).ok()?;
    let key = match usage {
        0x04..=0x73 => FROM_A[usage - 0x04],
        0xe0..=0xe7 => HELD[usage - 0xe0],
        _ => return None,
    };
    (key != 0).then_some(key)
}

/// Every key there is.
pub fn all() -> impl Iterator<Item = u16> {
    FROM_A.into_iter().chain(HELD)
}

/// The keys that type each character: those held, and the one pressed.
pub type Typed = HashMap<char, (Vec<u16>, u16)>;

/// How the console's keyboard layout types each character that takes one key, alone or with Shift or AltGr.
pub fn layout() -> Typed {
    let mut typed = Typed::from([('\n', (vec![], 28)), ('\t', (vec![], 15))]);
    let Ok(console) = File::open("/dev/tty0") else {
        return typed;
    };
    let held = [vec![], vec![SHIFT], vec![ALT_GR], vec![SHIFT, ALT_GR]];
    for (table, held) in (0..).zip(held) {
        for pressed in 1..128u8 {
            if let Some(character) = character(&console, table, pressed)
                // Only keys the keyboard has.
                && all().any(|key| key == u16::from(pressed))
            {
                typed
                    .entry(character)
                    .or_insert_with(|| (held.clone(), pressed.into()));
            }
        }
    }
    typed
}

/// The character a key types on the console, with what `table` stands for held: 1 is Shift and 2 AltGr.
fn character(console: &File, table: u8, key: u8) -> Option<char> {
    /// `KDGKBENT` and what it fills in, from the kernel's `linux/kd.h`.
    const GET_ENTRY: libc::Ioctl = 0x4b46;
    #[repr(C)]
    struct Entry {
        table: u8,
        index: u8,
        value: u16,
    }
    let mut entry = Entry {
        table,
        index: key,
        value: 0,
    };
    // SAFETY: the kernel reads and writes one `kbentry`, which `Entry` is laid out as, and which outlives the
    // call.
    #[allow(unsafe_code)]
    let asked = unsafe { libc::ioctl(console.as_raw_fd(), GET_ENTRY, &raw mut entry) };
    if asked != 0 {
        return None;
    }
    let character = match entry.value >> 8 {
        // A Latin-1 character, or a letter, which Caps Lock changes too.
        0 | 11 => char::from(entry.value.to_le_bytes()[0]),
        // Another kind of key, such as an arrow.
        1..=0xe => return None,
        // Any other Unicode character, which the kernel gives with these bits turned over.
        _ => char::from_u32(u32::from(entry.value ^ 0xf000))?,
    };
    (!character.is_control()).then_some(character)
}

#[cfg(test)]
mod tests {
    use super::key;

    #[test]
    fn a_usage_is_the_key_in_its_place() {
        // By name, from USB's usage tables and Linux's `input-event-codes.h`.
        let keys = [
            ("A", 0x04, 30),
            ("Z", 0x1d, 44),
            ("1", 0x1e, 2),
            ("0", 0x27, 11),
            ("Enter", 0x28, 28),
            ("Caps Lock", 0x39, 58),
            ("F1", 0x3a, 59),
            ("F12", 0x45, 88),
            ("Delete", 0x4c, 111),
            ("Up", 0x52, 103),
            ("Num Lock", 0x53, 69),
            ("keypad .", 0x63, 83),
            ("F13", 0x68, 183),
            ("F24", 0x73, 194),
            ("left Control", 0xe0, 29),
            ("right Super", 0xe7, 126),
        ];
        for (name, usage, linux) in keys {
            assert_eq!(key(usage), Some(linux), "{name}");
        }
        for none in [0, 3, 0x74, 0xdf, 0xe8, u64::MAX] {
            assert_eq!(key(none), None);
        }
    }
}
