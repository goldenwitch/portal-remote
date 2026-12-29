// SPDX-License-Identifier: BUSL-1.1
//! A keyboard and a pointer made for this computer, which it takes for ones that are plugged in.

use std::collections::{BTreeSet, HashMap};
use std::time::Duration;

use evdev::uinput::VirtualDevice;
use evdev::{
    AbsInfo, AbsoluteAxisCode, AttributeSet, EventType, InputEvent, KeyCode, RelativeAxisCode,
    UinputAbsSetup,
};

use super::keys;
use super::kms::Found;
use crate::{Button, Input, NotDone, Point};

/// How long after each key of a text the next is pressed, so that the console's reader keeps up.
const BETWEEN: Duration = Duration::from_millis(2);

/// How far the pointer goes across and down: its place on a display is a part of this.
const FAR: u64 = 65535;

/// Units of the wheel in one of its notches.
const NOTCH: i64 = 120;

pub struct Hands {
    keyboard: VirtualDevice,
    pointer: VirtualDevice,
    /// The keys that are down, and the pointer's buttons.
    held: BTreeSet<u16>,
    pressed: BTreeSet<Button>,
    /// How far the wheel has turned that does not make a notch yet, across and along.
    turned: [i64; 2],
}

impl Hands {
    /// # Errors
    ///
    /// Why they can't be made, as where the program isn't root's.
    pub fn new() -> Result<Self, String> {
        let make = || -> std::io::Result<Self> {
            // It does not ask for keys that are held to repeat: the viewer sends each repeat, so that they
            // stop when the connection does.
            let keyboard = VirtualDevice::builder()?
                .name("Portal Remote keyboard")
                .with_keys(&keys::all().map(KeyCode::new).collect::<AttributeSet<_>>())?
                .build()?;
            let far = AbsInfo::new(0, 0, FAR as i32, 0, 0, 0);
            let wheels = [
                RelativeAxisCode::REL_WHEEL,
                RelativeAxisCode::REL_HWHEEL,
                RelativeAxisCode::REL_WHEEL_HI_RES,
                RelativeAxisCode::REL_HWHEEL_HI_RES,
            ];
            let buttons = [
                Button::Left,
                Button::Right,
                Button::Middle,
                Button::Back,
                Button::Forward,
            ];
            let pointer = VirtualDevice::builder()?
                .name("Portal Remote pointer")
                .with_keys(&buttons.map(code).into_iter().collect::<AttributeSet<_>>())?
                .with_absolute_axis(&UinputAbsSetup::new(AbsoluteAxisCode::ABS_X, far))?
                .with_absolute_axis(&UinputAbsSetup::new(AbsoluteAxisCode::ABS_Y, far))?
                .with_relative_axes(&wheels.into_iter().collect::<AttributeSet<_>>())?
                .build()?;
            Ok(Self {
                keyboard,
                pointer,
                held: BTreeSet::new(),
                pressed: BTreeSet::new(),
                turned: [0; 2],
            })
        };
        make().map_err(|error| format!("this computer takes no keyboard: {error}"))
    }

    /// Whether a button of the pointer is down.
    pub fn has_down(&self, button: Button) -> bool {
        self.pressed.contains(&button)
    }

    /// Does an input. `aim` is how the pointer is put on the display that the input is on, if it is on one, or
    /// why it can't be.
    pub async fn act(
        &mut self,
        input: Input,
        aim: Option<Result<Aim, String>>,
    ) -> Result<(), NotDone> {
        let place = |at: &Point| {
            let aim = aim
                .clone()
                .unwrap_or_else(|| Err("it is on no display".to_owned()));
            aim.and_then(|aim| aim.at(at.x, at.y))
                .map_err(NotDone::This)
        };
        match input {
            Input::Key { code, down } => {
                let key = known(code)?;
                self.keyboard.emit(&[press(key, down)]).map_err(gone)?;
                if down {
                    self.held.insert(key);
                } else {
                    self.held.remove(&key);
                }
            }
            Input::Tap { code } => self.tap(&[], known(code)?).map_err(gone)?,
            Input::Text(text) => self.type_text(&text).await?,
            Input::Move(at) => self.put(place(&at)?)?,
            Input::Button { at, button, down } => {
                let place = match place(&at) {
                    Ok(place) => Some(place),
                    Err(why) if down => return Err(why),
                    // A button that is let go is let go wherever it is.
                    Err(_) => None,
                };
                if let Some(place) = place {
                    self.put(place)?;
                }
                let pressed = press(code(button).code(), down);
                self.pointer.emit(&[pressed]).map_err(gone)?;
                if down {
                    self.pressed.insert(button);
                } else {
                    self.pressed.remove(&button);
                }
            }
            Input::Scroll { at, across, along } => {
                self.put(place(&at)?)?;
                let turned = self.turn(across, along);
                self.pointer.emit(&turned).map_err(gone)?;
            }
        }
        Ok(())
    }

    /// Puts the pointer somewhere.
    fn put(&mut self, place: [InputEvent; 2]) -> Result<(), NotDone> {
        // The computer passes over a place that is where this pointer last was, though the person there may have
        // moved theirs since. So it is put a hair beside it first, which is within the same pixel.
        let beside = place.map(|event| {
            let value = event.value() ^ 1;
            InputEvent::new(event.event_type().0, event.code(), value)
        });
        self.pointer.emit(&beside).map_err(gone)?;
        self.pointer.emit(&place).map_err(gone)
    }

    /// Types `text`, or none of it where the keyboard can't type all of it: a command with a character left out
    /// is another command.
    async fn type_text(&mut self, text: &str) -> Result<(), NotDone> {
        let layout = keys::layout().map_err(NotDone::This)?;
        let typed: Result<Vec<_>, _> = text
            .chars()
            .map(|character| layout.get(&character).ok_or(character))
            .collect();
        let typed = typed.map_err(|character| {
            NotDone::This(format!(
                "this computer's keyboard layout has no key for {character:?}, so none of the text was typed"
            ))
        })?;
        // Keys that change others are let go meanwhile, so that the text comes out as it is, and so are those it
        // needs, which couldn't be pressed. Where it is cut short they stay so, which is what the viewer's being
        // stopped would do to them next.
        let needed: BTreeSet<_> = typed.iter().map(|typing| typing.key).collect();
        let held = self.held.iter().copied();
        let (change, rest): (Vec<_>, Vec<_>) = held.partition(|key| keys::changes_others(*key));
        let in_the_way: Vec<_> = rest
            .into_iter()
            .filter(|key| needed.contains(key))
            .collect();
        self.all(&change, false)?;
        self.all(&in_the_way, false)?;
        for typing in typed {
            // Pressed and let go with nothing awaited between, so that none is left down where the text is cut
            // short.
            self.tap(&typing.held, typing.key).map_err(gone)?;
            tokio::time::sleep(BETWEEN).await;
        }
        // The others would type themselves again.
        self.all(&change, true)
    }

    /// Presses or lets go of each of `keys`.
    fn all(&mut self, keys: &[u16], down: bool) -> Result<(), NotDone> {
        let events: Vec<_> = keys.iter().map(|key| press(*key, down)).collect();
        if events.is_empty() {
            return Ok(());
        }
        self.keyboard.emit(&events).map_err(gone)
    }

    /// Presses a key and lets it go, with others held.
    fn tap(&mut self, held: &[u16], key: u16) -> std::io::Result<()> {
        let down: Vec<_> = held
            .iter()
            .chain([&key])
            .map(|key| press(*key, true))
            .collect();
        let up: Vec<_> = [&key]
            .into_iter()
            .chain(held)
            .map(|key| press(*key, false))
            .collect();
        // Each is its own moment: the computer would see one that comes and goes at once as nothing.
        self.keyboard.emit(&down)?;
        self.keyboard.emit(&up)
    }

    /// Turns the wheel, by its fine units and by the whole notches they come to.
    fn turn(&mut self, across: i64, along: i64) -> Vec<InputEvent> {
        // Linux's wheel is positive upwards.
        let turns = [
            (
                across,
                RelativeAxisCode::REL_HWHEEL_HI_RES,
                RelativeAxisCode::REL_HWHEEL,
            ),
            (
                along.saturating_neg(),
                RelativeAxisCode::REL_WHEEL_HI_RES,
                RelativeAxisCode::REL_WHEEL,
            ),
        ];
        let mut events = Vec::new();
        for ((by, fine, whole), turned) in turns.into_iter().zip(&mut self.turned) {
            // More than any wheel turns at once.
            let by = by.clamp(-1000 * NOTCH, 1000 * NOTCH);
            *turned += by;
            for (axis, value) in [(fine, by), (whole, *turned / NOTCH)] {
                if value != 0 {
                    events.push(InputEvent::new(EventType::RELATIVE.0, axis.0, value as i32));
                }
            }
            *turned %= NOTCH;
        }
        events
    }
}

fn press(key: u16, down: bool) -> InputEvent {
    InputEvent::new(EventType::KEY.0, key, i32::from(down))
}

fn code(button: Button) -> KeyCode {
    match button {
        Button::Left => KeyCode::BTN_LEFT,
        Button::Right => KeyCode::BTN_RIGHT,
        Button::Middle => KeyCode::BTN_MIDDLE,
        Button::Back => KeyCode::BTN_SIDE,
        Button::Forward => KeyCode::BTN_EXTRA,
    }
}

fn known(code: u64) -> Result<u16, NotDone> {
    keys::key(code).ok_or_else(|| NotDone::This("this computer has no such key".to_owned()))
}

fn gone(error: std::io::Error) -> NotDone {
    NotDone::All(format!("this computer takes no more input: {error}"))
}

/// How the pointer is put on a display. There is one pointer, which goes over everything the computer shows, and
/// a display is a part of that.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Aim {
    size: (u64, u64),
    /// Where the display starts in everything the computer shows, and how large that is.
    at: (u64, u64),
    whole: (u64, u64),
}

/// How to aim at each display that can be. Those that each show a part of one picture, as with X, say where they
/// are in it, even one that is left alone. Where each has a picture of its own, only what drew them knows how they
/// lie, and a click might land on another. One that says nothing is everything there is, if it is alone.
pub fn aims(found: &[Found]) -> HashMap<String, Aim> {
    let shown: Vec<_> = found
        .iter()
        .filter_map(|found| {
            Some((
                &found.display.name,
                found.display.size.clone().ok()?,
                found.place,
            ))
        })
        .collect();
    if let [(name, size, None)] = shown.as_slice() {
        let aim = Aim {
            size: *size,
            at: (0, 0),
            whole: *size,
        };
        return HashMap::from([((*name).clone(), aim)]);
    }
    let pictures: BTreeSet<_> = shown
        .iter()
        .map(|(_, _, place)| place.map(|it| it.picture))
        .collect();
    if pictures.len() != 1 {
        return HashMap::new();
    }
    let wide = |(across, down): (u32, u32)| (u64::from(across), u64::from(down));
    shown
        .into_iter()
        .filter_map(|(name, size, place)| {
            let place = place?;
            let aim = Aim {
                size,
                at: wide(place.at),
                whole: wide(place.whole),
            };
            Some((name.clone(), aim))
        })
        .collect()
}

impl Aim {
    /// The pointer at a pixel of the display.
    fn at(self, x: u64, y: u64) -> Result<[InputEvent; 2], String> {
        if x >= self.size.0 || y >= self.size.1 {
            return Err("it is past the display's edge".to_owned());
        }
        // The middle of the pixel, so that it is the same one once the computer has scaled it back.
        let part = |at: u64, of: u64| ((2 * at + 1) * FAR / (2 * of)) as i32;
        let axis =
            |axis: AbsoluteAxisCode, value| InputEvent::new(EventType::ABSOLUTE.0, axis.0, value);
        Ok([
            axis(AbsoluteAxisCode::ABS_X, part(self.at.0 + x, self.whole.0)),
            axis(AbsoluteAxisCode::ABS_Y, part(self.at.1 + y, self.whole.1)),
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::super::kms::Place;
    use super::*;
    use crate::Display;

    fn found(name: &str, size: (u64, u64), place: Option<Place>) -> Found {
        Found {
            display: Display {
                name: name.to_owned(),
                label: String::new(),
                size: Ok(size),
            },
            place,
        }
    }

    /// The pixel of everything shown that the pointer is put on.
    fn pixel(aim: Aim, x: u64, y: u64) -> (u64, u64) {
        let [across, down] = aim.at(x, y).expect("on the display");
        let back = |event: InputEvent, of: u64| event.value() as u64 * of / FAR;
        (back(across, aim.whole.0), back(down, aim.whole.1))
    }

    #[test]
    fn a_point_is_the_pixel_it_was() {
        let aims = aims(&[found("main", (3840, 2160), None)]);
        for (x, y) in [(0, 0), (1, 1), (1919, 1079), (3839, 2159)] {
            assert_eq!(pixel(aims["main"], x, y), (x, y));
        }
        assert!(aims["main"].at(3840, 0).is_err());
        assert!(aims["main"].at(0, 2160).is_err());
    }

    #[test]
    fn a_display_beside_another_is_aimed_at_where_it_is() {
        let place = |at| {
            Some(Place {
                picture: (0, 40),
                whole: (3840, 1080),
                at,
            })
        };
        let size = (1920, 1080);
        let aims = aims(&[
            found("left", size, place((0, 0))),
            found("right", size, place((1920, 0))),
        ]);
        assert_eq!(pixel(aims["left"], 100, 100), (100, 100));
        assert_eq!(pixel(aims["right"], 100, 100), (2020, 100));
        assert!(aims["left"].at(1920, 0).is_err());
        // The other is unplugged, and the picture is as wide as it was.
        let alone = super::aims(&[found("right", size, place((1920, 0)))]);
        assert_eq!(alone["right"], aims["right"]);
    }

    #[test]
    fn displays_with_pictures_of_their_own_are_not_aimed_at() {
        let place = |picture| {
            Some(Place {
                picture: (0, picture),
                whole: (1920, 1080),
                at: (0, 0),
            })
        };
        let size = (1920, 1080);
        let two = [found("one", size, place(1)), found("other", size, place(2))];
        assert_eq!(aims(&two), HashMap::new());
        assert_eq!(
            aims(&[found("one", size, place(1)), found("fb0", size, None)]),
            HashMap::new()
        );
    }
}
