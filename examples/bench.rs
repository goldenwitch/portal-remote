// SPDX-License-Identifier: BUSL-1.1
//! What `bench/linux.py` runs in a virtual machine: a viewer and the computer shown in one program, over a
//! session in memory, with the machine's own displays and keys.
//!
//! It reads what to do from its input, a line each. `see <file>` writes each display's picture to
//! `<file>-<display>.ppm` once it stops changing, keeping the picture for the next time. `gone <display>` waits
//! for a kept picture to end. `text <text>` types it and Enter, `tap <usage>` a key, and `click <display> <x> <y>`
//! clicks there. `drag <display> <x> <y> <x> <y>` drags with the left button, and `paste <display> <x> <y>` clicks the
//! right one. `lag <display>` measures what shows how late, and what it takes when nothing changes. `down`, `move` and `up` do the parts of a drag. `press <usage>` and `release <usage>` hold a key down. `stop` ends the sharing.
//!
//! `bench desktop [<x> <y>]` stands in for a desktop instead: it takes over every display, and draws on each
//! from its own memory, starting at `x`, `y` of it. It ends once there is a file `/tmp/end`. `bench events` says what
//! the pointer does, and `bench lock` gives the console a layout that switches to another, until `bench unlock`.
//! `bench pasting` pastes, as another program does. `bench graphics` takes the console from what is shown, until `bench console`.

#[cfg(not(target_os = "linux"))]
fn main() {}

#[cfg(target_os = "linux")]
#[tokio::main]
async fn main() {
    match std::env::args().nth(1).as_deref() {
        Some("desktop") => desktop::run(),
        Some("events") => events(),
        Some("lock") => lock(true),
        Some("unlock") => lock(false),
        Some("pasting") => pasting(),
        Some("graphics") => graphics(true),
        Some("console") => graphics(false),
        _ => linux::run().await,
    }
}

/// Has Caps Lock's key lock left Control in its place, as Debian's layouts for many languages do, or be itself again.
#[cfg(target_os = "linux")]
fn lock(on: bool) {
    /// `KDSKBENT`, from `linux/kd.h`, and `K_CTRLLLOCK` and `K_CAPS`, from `linux/keyboard.h`.
    const SET: libc::Ioctl = 0x4b47;
    const LOCK: u16 = 0x0a06;
    const ITSELF: u16 = 0x0207;
    let [low, high] = if on { LOCK } else { ITSELF }.to_le_bytes();
    let entry = [0u8, 58, low, high];
    set(SET, entry.as_ptr() as libc::c_ulong);
    println!("DONE {}", if on { "lock" } else { "unlock" });
}

/// Pastes on the console, as another program does, which waits for as long as nothing there reads.
#[cfg(target_os = "linux")]
fn pasting() {
    /// `TIOCLINUX`, and its `TIOCL_PASTESEL`, from `linux/tiocl.h`.
    const ASK: libc::Ioctl = 0x541c;
    let paste = [3u8];
    set(ASK, paste.as_ptr() as libc::c_ulong);
}

/// Takes the console from what is shown, as a desktop does, or gives it back.
#[cfg(target_os = "linux")]
fn graphics(on: bool) {
    /// `KDSETMODE`, from `linux/kd.h`, which is given `KD_GRAPHICS` or `KD_TEXT`.
    const SET: libc::Ioctl = 0x4b3a;
    set(SET, on.into());
    println!("DONE {}", if on { "graphics" } else { "console" });
}

#[cfg(target_os = "linux")]
fn set(what: libc::Ioctl, to: libc::c_ulong) {
    use std::os::fd::AsRawFd;
    let console = std::fs::File::open("/dev/tty0").expect("the console");
    #[allow(unsafe_code)]
    // SAFETY: `to` is a number, or where what the kernel reads is, which outlives the call.
    let asked = unsafe { libc::ioctl(console.as_raw_fd(), what, to) };
    assert_eq!(asked, 0);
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
    use portal_remote::{Button, Connection, Image, Input, Picture, Point, Viewer, remote, shown};
    use tokio::io::{AsyncBufReadExt, BufReader};
    use tokio::time::{Instant, sleep, timeout};

    pub async fn run() {
        let (one, other, _session) = sides_as(&remote::contract(), remote::viewer::SIDE)
            .await
            .expect("both sides");
        let (_up, connection) = Connection::new();
        let system = Arc::new(Linux::new());
        let (bindings, sharing) = shown(system, connection.clone());
        let _showing = bindings.run(other).expect("bindings");
        let viewer = Viewer::<Memory>::new();
        let viewing = Viewer::<Memory>::bindings().run(one).expect("bindings");
        viewer.join(viewing.kinds(), connection);
        sharing.allow();
        viewer.ready().await.expect("let in");
        let mut pictures = HashMap::new();

        println!("READY");
        let mut lines = BufReader::new(tokio::io::stdin()).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            let (what, rest) = line.split_once(' ').unwrap_or((&line, ""));
            match what {
                "see" => see(&viewer, &mut pictures, rest).await,
                "gone" => gone(&mut pictures, rest).await,
                "text" => done(&viewer, Input::Text(format!("{rest}\n"))).await,
                "tap" => done(&viewer, Input::Tap { code: usage(rest) }).await,
                "press" | "release" => {
                    let (code, down) = (usage(rest), what == "press");
                    done(&viewer, Input::Key { code, down }).await;
                }
                "click" => press(&viewer, rest, Button::Left).await,
                "paste" => press(&viewer, rest, Button::Right).await,
                "drag" => press(&viewer, rest, Button::Left).await,
                "down" | "up" => {
                    let (at, button) = (places(rest).remove(0), Button::Left);
                    let down = what == "down";
                    done(&viewer, Input::Button { at, button, down }).await;
                }
                "move" => done(&viewer, Input::Move(places(rest).remove(0))).await,
                "lag" => lag(&viewer, &mut pictures, rest).await,
                "stop" => {
                    sharing.stop("the bench is over");
                    sharing.released().await;
                }
                other => println!("what is {other}?"),
            }
            println!("DONE {what}");
        }
    }

    /// Says how long it takes to show what is typed, and what another program writes on the console, each after nothing
    /// has changed for a while; and how much of a processor both sides take while nothing does.
    async fn lag(viewer: &Viewer<Memory>, pictures: &mut HashMap<String, Picture>, display: &str) {
        let picture = pictures.get_mut(display).expect("a kept picture");
        let console = std::fs::OpenOptions::new().write(true).open("/dev/tty1");
        let mut console = console.expect("the console");
        let mut took = [Vec::new(), Vec::new()];
        for at in 0..14 {
            tokio::time::sleep(Duration::from_millis(1100)).await;
            let before = picture.latest().image;
            let sent = Instant::now();
            if at % 2 == 0 {
                viewer.send(Input::Tap { code: 0x04 }).expect("sent");
            } else {
                std::io::Write::write_all(&mut console, b"b").expect("written");
            }
            while picture.latest().image == before {
                assert!(picture.changed().await, "it goes on");
            }
            took[at % 2].push(sent.elapsed().as_millis());
        }
        took.iter_mut().for_each(|took| took.sort_unstable());
        let used = || {
            let stat = std::fs::read_to_string("/proc/self/stat").expect("its own");
            let numbers: Vec<_> = stat
                .rsplit(')')
                .next()
                .unwrap_or_default()
                .split(' ')
                .collect();
            // In hundredths of a second, as itself and in the kernel.
            [12, 13]
                .map(|at| numbers[at].parse::<u32>().expect("a time"))
                .iter()
                .sum::<u32>()
        };
        tokio::time::sleep(Duration::from_secs(1)).await;
        let before = used();
        tokio::time::sleep(Duration::from_secs(5)).await;
        let idle = f64::from(used() - before) / 5.0;
        let [typed, written] = took.map(|took| format!("{} ms ({})", took[3], took[6]));
        println!("LAG typed {typed}, written {written}, idle {idle:.0}% of a processor");
    }

    fn usage(text: &str) -> u64 {
        text.parse().expect("a usage")
    }

    /// Sends an input, and says why if it was not done.
    async fn done(viewer: &Viewer<Memory>, input: Input) {
        // One that the computer gave up on ends the inputs, and they are taken again at once.
        viewer.ready().await.expect("let in");
        let sent = viewer.send(input).expect("sent");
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

    /// A display, and one or more places on it.
    fn places(at: &str) -> Vec<Point> {
        let mut parts = at.split(' ');
        let display = parts.next().expect("a display");
        let numbers: Vec<u64> = parts.map(|n| n.parse().expect("x or y")).collect();
        let places = numbers.as_chunks::<2>().0.iter().map(|at| Point {
            display: display.to_owned(),
            x: at[0],
            y: at[1],
        });
        places.collect()
    }

    /// Presses a button at one place, and lets it go there or at another.
    async fn press(viewer: &Viewer<Memory>, at: &str, button: Button) {
        let places = places(at);
        let (from, to) = (&places[0], &places[places.len() - 1]);
        let button = |at: &Point, down| {
            let at = at.clone();
            Input::Button { at, button, down }
        };
        done(viewer, button(from, true)).await;
        if from != to {
            done(viewer, Input::Move(to.clone())).await;
        }
        done(viewer, button(to, false)).await;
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
