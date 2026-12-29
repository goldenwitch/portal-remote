// SPDX-License-Identifier: BUSL-1.1
//! What `bench/linux.py` runs in a virtual machine: a viewer and the computer shown in one program, over a
//! session in memory, with the machine's own displays and keys.
//!
//! It reads what to do from its input, a line each. `see <file>` writes each display's picture to
//! `<file>-<display>.ppm` once it stops changing, keeping the picture for the next time. `gone <display>` waits
//! for a kept picture to end. `text <text>` types it and Enter, `tap <usage>` a key, and `click <display> <x> <y>`
//! clicks there. `press <usage>` and `release <usage>` hold a key down, as another user. `stop` ends the sharing.
//!
//! `bench desktop [<x> <y>]` stands in for a desktop instead: it takes over every display, and draws on each
//! from its own memory, starting at `x`, `y` of it. It ends once there is a file `/tmp/end`. `bench events` says what
//! the pointer does, and `bench debian` gives the console a layout like Debian's.

#[cfg(not(target_os = "linux"))]
fn main() {}

#[cfg(target_os = "linux")]
#[tokio::main]
async fn main() {
    match std::env::args().nth(1).as_deref() {
        Some("desktop") => desktop::run(),
        Some("events") => events(),
        Some("debian") => debian(),
        _ => linux::run().await,
    }
}

/// Gives the console what Debian's layouts for many languages have: a Caps Lock key that locks left Control, and a
/// table of letters for that. The kernel's own has neither.
#[cfg(target_os = "linux")]
fn debian() {
    use std::os::fd::AsRawFd;
    /// `KDGKBENT` and `KDSKBENT`, from `linux/kd.h`, and `K_CTRLLLOCK`, from `linux/keyboard.h`.
    const GET: libc::Ioctl = 0x4b46;
    const SET: libc::Ioctl = 0x4b47;
    const LOCK: u16 = 0x0a06;
    let console = std::fs::File::open("/dev/tty0").expect("the console");
    let entry = |ask, table: u8, key: u8, value: u16| {
        let value = value.to_le_bytes();
        let mut entry = [table, key, value[0], value[1]];
        #[allow(unsafe_code)] // SAFETY: a `kbentry` is these four bytes, which outlive the call.
        let asked = unsafe { libc::ioctl(console.as_raw_fd(), ask, entry.as_mut_ptr()) };
        assert_eq!(asked, 0, "table {table}, key {key}");
        u16::from_le_bytes([entry[2], entry[3]])
    };
    for table in [0, 1] {
        for key in 1..128 {
            // A letter comes from the other table with the lock on, and the rest from its own.
            let is_letter = entry(GET, table, key, 0) >> 8 == 11;
            let value = entry(GET, table ^ u8::from(is_letter), key, 0);
            entry(SET, table | 64, key, value);
            let own = entry(GET, table, key, 0);
            entry(SET, table, key, own & if is_letter { 0xff } else { 0xffff });
        }
        entry(SET, table, 58, LOCK);
        entry(SET, table | 64, 58, LOCK);
    }
    println!("DONE debian");
}

/// Says each thing the pointer does, as the computer's programs are told it.
#[cfg(target_os = "linux")]
fn events() {
    let pointer =
        evdev::enumerate().find(|(_, device)| device.name() == Some("Portal Remote pointer"));
    let (_, mut pointer) = pointer.expect("the pointer");
    println!("LISTENING");
    loop {
        for event in pointer.fetch_events().expect("events") {
            println!("event {:?}", event.destructure());
        }
    }
}

#[cfg(target_os = "linux")]
mod desktop {
    use std::fs::{self, File, OpenOptions};
    use std::os::fd::{AsFd, BorrowedFd};

    use drm::Device as _;
    use drm::buffer::{Buffer, DrmFourcc};
    use drm::control::{Device as _, connector};

    struct Card(File);

    impl AsFd for Card {
        fn as_fd(&self) -> BorrowedFd<'_> {
            self.0.as_fd()
        }
    }
    impl drm::Device for Card {}
    impl drm::control::Device for Card {}

    pub fn run() {
        let mut from = std::env::args()
            .skip(2)
            .map(|part| part.parse().expect("a number"));
        let from = (from.next().unwrap_or(0), from.next().unwrap_or(0));
        let entries = fs::read_dir("/dev/dri").expect("cards").flatten();
        let paths = entries.map(|entry| entry.path());
        let cards: Vec<_> = paths
            .filter(|path| path.display().to_string().contains("card"))
            .collect();
        // Each stays open, and with it what it shows.
        let mut showing = Vec::new();
        for path in cards {
            let card = OpenOptions::new().read(true).write(true).open(path);
            let card = Card(card.expect("a card"));
            card.acquire_master_lock()
                .expect("no one else has the card");
            show(&card, from, showing.len() as u8);
            showing.push(card);
        }
        println!("DESKTOP");
        // Told to end, it shows nothing for a while before it does, as a desktop that is slow to end.
        while !std::path::Path::new("/tmp/end").exists() {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        for card in &showing {
            for crtc in card.resource_handles().expect("displays").crtcs() {
                let _ = card.set_crtc(*crtc, None, (0, 0), &[], None);
            }
        }
        std::thread::sleep(std::time::Duration::from_secs(4));
    }

    /// Draws on a card's display.
    fn show(card: &Card, (x, y): (u32, u32), shade: u8) {
        let resources = card.resource_handles().expect("displays");
        let connectors = resources.connectors().iter();
        let mut connectors =
            connectors.map(|handle| card.get_connector(*handle, true).expect("one"));
        let connected = connectors.find(|it| it.state() == connector::State::Connected);
        let connected = connected.expect("a display");
        let mode = connected.modes()[0];
        let (width, height) = (u32::from(mode.size().0) + x, u32::from(mode.size().1) + y);
        let mut memory = card
            .create_dumb_buffer((width, height), DrmFourcc::Xrgb8888, 32)
            .expect("memory");
        let stride = memory.pitch() as usize;
        {
            let mut map = card.map_dumb_buffer(&mut memory).expect("mapped");
            for (row, line) in map.chunks_mut(stride).enumerate() {
                for (column, pixel) in line.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                    *pixel = [(column / 4) as u8, (row / 4) as u8, 200 - 90 * shade, 0];
                }
            }
        }
        let shown = card
            .add_framebuffer(&memory, 24, 32)
            .expect("a framebuffer");
        let connector = [connected.handle()];
        card.set_crtc(
            resources.crtcs()[0],
            Some(shown),
            (x, y),
            &connector,
            Some(mode),
        )
        .expect("shown");
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::collections::HashMap;
    use std::io::Write;
    use std::sync::Arc;
    use std::time::Duration;

    use contracts_behaviors::testing::sides_as;
    use contracts_portal::memory::Memory;
    use portal_remote::linux::Linux;
    use portal_remote::{
        Button, Connection, Hands, Image, Input, Picture, Point, Viewer, remote, shown,
    };
    use tokio::io::{AsyncBufReadExt, BufReader};
    use tokio::time::{Instant, sleep, timeout};

    pub async fn run() {
        let (one, other, _session) = sides_as(&remote::contract(), remote::viewer::SIDE)
            .await
            .expect("both sides");
        let (_up, connection) = Connection::new();
        let system = Arc::new(Linux::new().expect("this computer"));
        let (bindings, sharing) = shown(system, connection.clone());
        let _showing = bindings.run(other).expect("bindings");
        let viewer = Viewer::<Memory>::new();
        let viewing = Viewer::<Memory>::bindings().run(one).expect("bindings");
        viewer.join(viewing.kinds(), connection);
        sharing.allow();
        let hands = viewer.hands().await.expect("hands");
        let other = viewer.hands().await.expect("another user's");
        let mut pictures = HashMap::new();

        println!("READY");
        let mut lines = BufReader::new(tokio::io::stdin()).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            let (what, rest) = line.split_once(' ').unwrap_or((&line, ""));
            match what {
                "see" => see(&viewer, &mut pictures, rest).await,
                "gone" => gone(&mut pictures, rest).await,
                "text" => done(&hands, Input::Text(format!("{rest}\n"))).await,
                "tap" => done(&hands, Input::Tap { code: usage(rest) }).await,
                "press" | "release" => {
                    let (code, down) = (usage(rest), what == "press");
                    done(&other, Input::Key { code, down }).await;
                }
                "click" => click(&hands, rest).await,
                "stop" => {
                    sharing.stop("the bench is over");
                    sharing.released().await;
                }
                other => println!("what is {other}?"),
            }
            println!("DONE {what}");
        }
    }

    fn usage(text: &str) -> u64 {
        text.parse().expect("a usage")
    }

    /// Sends an input, and says why if it was not done.
    async fn done(hands: &Hands, input: Input) {
        let sent = hands.send(input).expect("sent");
        if let Err(why) = sent.arrived().await {
            println!("NOT DONE {why}");
        }
    }

    /// Waits for a picture to end, and says why it did.
    async fn gone(pictures: &mut HashMap<String, Picture>, display: &str) {
        let picture = pictures.get_mut(display).expect("a kept picture");
        let ends = async { while picture.latest().ended.is_none() && picture.changed().await {} };
        let _ = timeout(Duration::from_secs(5), ends).await;
        println!("ENDED {:?}", picture.latest().ended);
    }

    async fn click(hands: &Hands, at: &str) {
        let mut parts = at.split(' ');
        let mut part = || parts.next().expect("a display, x and y");
        let at = Point {
            display: part().to_owned(),
            x: part().parse().expect("x"),
            y: part().parse().expect("y"),
        };
        for down in [true, false] {
            let (at, button) = (at.clone(), Button::Left);
            done(hands, Input::Button { at, button, down }).await;
        }
    }

    /// Says the displays, and writes each one's picture.
    async fn see(viewer: &Viewer<Memory>, pictures: &mut HashMap<String, Picture>, file: &str) {
        // The displays are looked for once a second.
        sleep(Duration::from_millis(1500)).await;
        let displays = viewer.displays().borrow().list.clone().unwrap_or_default();
        for display in displays {
            println!(
                "display {:?} {:?} {:?}",
                display.name, display.label, display.size
            );
            if display.size.is_err() {
                continue;
            }
            let name = display.name.clone();
            let picture = pictures
                .entry(name)
                .or_insert_with(|| viewer.picture(&display.name));
            let asked = Instant::now();
            let first = async { while !picture.latest().current && picture.changed().await {} };
            let first = timeout(Duration::from_secs(20), first).await;
            println!("first picture {first:?} after {:?}", asked.elapsed());
            // Still for this long is done changing.
            while let Ok(true) = timeout(Duration::from_secs(1), picture.changed()).await {
                picture.latest();
            }
            let latest = picture.latest();
            match latest.image {
                Some(image) => write(&format!("{file}-{}.ppm", display.name), &image),
                None => println!("no picture: {:?}", latest.ended),
            }
        }
    }

    fn write(path: &str, image: &Image) {
        let mut file = format!("P6\n{} {}\n255\n", image.width(), image.height()).into_bytes();
        for pixel in image.pixels().as_chunks::<4>().0 {
            file.extend_from_slice(&pixel[..3]);
        }
        let written = std::fs::File::create(path).and_then(|mut to| to.write_all(&file));
        written.expect("the picture is written");
    }
}
