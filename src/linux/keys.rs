// SPDX-License-Identifier: BUSL-1.1
//! Which of Linux's keys a USB usage is, and which keys type a character.

use std::collections::{BTreeSet, HashMap};
use std::fs::{self, File};
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};

/// Linux's key for each usage of USB's keyboard page from `0x04`, letter A, to `0x73`, F24.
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

/// From `0x74`: what some keyboards have beside the others, such as Open, Copy and the volume keys.
const FROM_EXECUTE: [u16; 14] = [
    134, 138, 130, 132, 128, 129, 131, 137, 133, 135, 136, 113, 115, 114,
];

/// The keys that keyboards of some languages have and others don't, by usage: the comma of a Brazilian keypad,
/// the key beside right Shift on Brazilian and Japanese keyboards, and those by the space bar of Japanese and
/// Korean ones.
const INTERNATIONAL: [(usize, u16); 12] = [
    (0x85, 121),
    (0x87, 89),
    (0x88, 93),
    (0x89, 124),
    (0x8a, 92),
    (0x8b, 94),
    (0x8c, 95),
    (0x90, 122),
    (0x91, 123),
    (0x92, 90),
    (0x93, 91),
    (0x94, 85),
];

/// Linux's key for a usage of USB's keyboard page.
pub fn key(usage: u64) -> Option<u16> {
    let usage = usize::try_from(usage).ok()?;
    match usage {
        0x04..=0x73 => Some(FROM_A[usage - 0x04]),
        0x74..=0x81 => Some(FROM_EXECUTE[usage - 0x74]),
        0xe0..=0xe7 => Some(HELD[usage - 0xe0]),
        _ => {
            let found = INTERNATIONAL.iter().find(|key| key.0 == usage);
            found.map(|key| key.1)
        }
    }
}

/// Every key there is.
pub fn all() -> impl Iterator<Item = u16> {
    let international = INTERNATIONAL.iter().map(|key| key.1);
    let named = FROM_A.into_iter().chain(FROM_EXECUTE).chain(HELD);
    named.chain(international)
}

/// Whether a key changes what others do while it is held: Control, Shift, Alt or Super.
pub fn changes_others(key: u16) -> bool {
    HELD.contains(&key)
}

/// The keys that type a character.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Typing {
    /// Those held while it is pressed.
    pub held: Vec<u16>,
    pub key: u16,
}

/// How the console's keyboard layout types each character that takes one key, alone or with Shift or AltGr.
/// Asked for as text is typed, since both the layout and Caps Lock can change.
///
/// # Errors
///
/// Why the text could come out as something else.
pub fn layout(lock: &mut Lock) -> Result<HashMap<char, Typing>, String> {
    let console = File::open("/dev/tty0").map_err(|_| "this computer has no console".to_owned())?;
    if !types_text(&console) {
        return Err(
            "a desktop is running, which doesn't say how its keyboard is laid out".to_owned(),
        );
    }
    let locked = lock.now(&console)?;
    let typing = |held, key| Typing { held, key };
    let mut typed = HashMap::from([('\n', typing(vec![], 28)), ('\t', typing(vec![], 15))]);
    let keys: BTreeSet<u16> = all().collect();
    for table in [0, 1, 2, 3u8] {
        for key in 1..128u8 {
            if !keys.contains(&key.into()) {
                continue;
            }
            let entry = entry(&console, table ^ locked.table, key);
            let Some((character, is_letter)) = entry.and_then(character) else {
                continue;
            };
            // Caps Lock does to a letter what Shift does, so with it on, Shift is the other way round.
            let shifted = (table & 1 != 0) != (is_letter && locked.letters);
            let shift = shifted.then_some(SHIFT);
            let alt_gr = (table & 2 != 0).then_some(ALT_GR);
            typed
                .entry(character)
                .or_insert_with(|| typing(shift.into_iter().chain(alt_gr).collect(), key.into()));
        }
    }
    Ok(typed)
}

/// Whether the console makes text of what is typed. A desktop has it leave the keyboard alone.
fn types_text(console: &File) -> bool {
    /// `KDGKBMODE`, and `K_XLATE` and `K_UNICODE`, from the kernel's `linux/kd.h`.
    const GET_MODE: libc::Ioctl = 0x4b44;
    const TEXT: [libc::c_int; 2] = [1, 3];
    let mut mode: libc::c_int = -1;
    // SAFETY: the kernel writes one int where it is told to, which outlives the call.
    #[allow(unsafe_code)]
    let asked = unsafe { libc::ioctl(console.as_raw_fd(), GET_MODE, &raw mut mode) };
    asked == 0 && TEXT.contains(&mode)
}

/// What Caps Lock does to the next key, now.
#[derive(Default)]
struct Locked {
    /// Letters come out as with Shift.
    letters: bool,
    /// What the layout's table is changed by.
    table: u8,
}

/// Reads whether Caps Lock is on.
#[derive(Default)]
pub struct Lock {
    /// Made when a layout needs it.
    light: Option<Light>,
}

impl Lock {
    fn now(&mut self, console: &File) -> Result<Locked, String> {
        const CAPS_LOCK: u8 = 58;
        /// Caps Lock itself, and left Control's lock: `K_CAPS` and `K_CTRLLLOCK`, from `linux/keyboard.h`.
        const ITSELF: u16 = 0x0207;
        const BY_CONTROL: u16 = 0x0a06;
        const LOCKS: std::ops::RangeInclusive<u16> = 0x0a00..=0x0aff;
        let mut locked = Locked::default();
        match entry(console, 0, CAPS_LOCK) {
            Some(ITSELF) => locked.letters = caps_lock(console),
            // Debian's layouts for languages with letters past ASCII have a table for Caps Lock, chosen by this lock.
            // No one is told of it but the lights on keyboards.
            Some(BY_CONTROL) => {
                let light = match &self.light {
                    Some(light) => light,
                    None => self.light.insert(Light::new().ok_or_else(unknown)?),
                };
                if light.is_on().ok_or_else(unknown)? {
                    locked.table = 1 << (BY_CONTROL & 0xff);
                }
            }
            Some(other) if LOCKS.contains(&other) => return Err(unknown()),
            // The key does something else, so nothing is locked.
            _ => {}
        }
        Ok(locked)
    }
}

fn unknown() -> String {
    "this computer doesn't say whether Caps Lock is on, so none of the text was typed".to_owned()
}

/// A keyboard with nothing but a light, which is on while left Control's lock is.
struct Light {
    /// It is there for as long as this is open.
    _device: File,
    /// The light, in `/sys`.
    light: PathBuf,
}

impl Light {
    fn new() -> Option<Self> {
        /// What makes a device, from the kernel's `linux/uinput.h`, and the kind and number of the light.
        const SET_KIND: libc::Ioctl = 0x4004_5564;
        const SET_LIGHT: libc::Ioctl = 0x4004_5569;
        const SET_UP: libc::Ioctl = 0x405c_5503;
        const CREATE: libc::Ioctl = 0x5501;
        const NAME: libc::Ioctl = 0x8040_552c_u32 as libc::Ioctl;
        const LIGHTS: libc::c_ulong = 0x11;
        const CAPS_LOCK: libc::c_ulong = 1;
        let mut open = File::options();
        let device = open.read(true).write(true).open("/dev/uinput").ok()?;
        // `uinput_setup`: four numbers for what it is, its name, and one more.
        let mut set_up = [0u8; 92];
        set_up[8..27].copy_from_slice(b"Portal Remote light");
        let mut name = [0u8; 64];
        // SAFETY: the kernel reads `uinput_setup`'s 92 bytes and writes at most 64 of the name, all of which outlive
        // the calls. The others are given numbers.
        #[allow(unsafe_code)]
        let made = unsafe {
            let device = device.as_raw_fd();
            libc::ioctl(device, SET_KIND, LIGHTS) == 0
                && libc::ioctl(device, SET_LIGHT, CAPS_LOCK) == 0
                && libc::ioctl(device, SET_UP, set_up.as_ptr()) == 0
                && libc::ioctl(device, CREATE) == 0
                && libc::ioctl(device, NAME, name.as_mut_ptr()) >= 0
        };
        let name = made.then(|| name.split(|byte| *byte == 0).next())??;
        let name = std::str::from_utf8(name).ok()?;
        Some(Self {
            _device: device,
            light: Path::new("/sys/class/leds").join(format!("{name}::capslock")),
        })
    }

    /// Whether it is on, or none where this computer has no lights for keyboards.
    fn is_on(&self) -> Option<bool> {
        const FOLLOWS: &str = "kbd-ctrlllock";
        let trigger = self.light.join("trigger");
        let follows = fs::read_to_string(&trigger).ok()?;
        if !follows.contains(&format!("[{FOLLOWS}]")) {
            fs::write(&trigger, FOLLOWS).ok()?;
        }
        let bright = fs::read_to_string(self.light.join("brightness")).ok()?;
        Some(bright.trim() != "0")
    }
}

/// Whether Caps Lock is on, where the console keeps it itself.
fn caps_lock(console: &File) -> bool {
    /// `KDGKBLED`, and `K_CAPSLOCK` in what it gives, from the kernel's `linux/kd.h`.
    const GET_LOCKS: libc::Ioctl = 0x4b64;
    const CAPS_LOCK: u8 = 4;
    let mut locks = 0u8;
    // SAFETY: the kernel writes one byte where it is told to, which outlives the call.
    #[allow(unsafe_code)]
    let asked = unsafe { libc::ioctl(console.as_raw_fd(), GET_LOCKS, &raw mut locks) };
    asked == 0 && locks & CAPS_LOCK != 0
}

/// What a key does on the console, with what `table` stands for held: 1 is Shift, 2 AltGr, and 64 left Control.
fn entry(console: &File, table: u8, key: u8) -> Option<u16> {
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
    (asked == 0).then_some(entry.value)
}

/// The character that a key types, by what it does, and whether it is a letter, which Caps Lock changes.
fn character(entry: u16) -> Option<(char, bool)> {
    const LETTER: u16 = 11;
    let kind = entry >> 8;
    let character = match kind {
        // A Latin-1 character.
        0 | LETTER => char::from(entry.to_le_bytes()[0]),
        // Another kind of key, such as an arrow.
        1..=0xe => return None,
        // Any other Unicode character, which the kernel gives with these bits turned over.
        _ => char::from_u32(u32::from(entry ^ 0xf000))?,
    };
    (!character.is_control()).then_some((character, kind == LETTER))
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
            ("volume down", 0x81, 114),
            ("/ on a Brazilian keyboard", 0x87, 89),
            ("the yen sign on a Japanese one", 0x89, 124),
            ("left Control", 0xe0, 29),
            ("right Super", 0xe7, 126),
        ];
        for (name, usage, linux) in keys {
            assert_eq!(key(usage), Some(linux), "{name}");
        }
        for none in [0, 3, 0x82, 0x86, 0xdf, 0xe8, u64::MAX] {
            assert_eq!(key(none), None);
        }
    }
}
