// SPDX-License-Identifier: BUSL-1.1
//! A keyboard and a pointer made for this computer, which it takes for ones that are plugged in.

use std::time::Duration;

use evdev::uinput::VirtualDevice;
use evdev::{
    AbsInfo, AbsoluteAxisCode, AttributeSet, EventType, InputEvent, KeyCode, RelativeAxisCode,
    UinputAbsSetup,
};

use super::keys;
use crate::{Button, Display, Input, Point};

/// How long after each key of a text the next is pressed, so that the console's reader keeps up.
const BETWEEN: Duration = Duration::from_millis(2);

/// How far the pointer goes across and down: its place on a display is a part of this.
const FAR: u64 = 65535;

/// Units of the wheel in one of its notches.
const NOTCH: i64 = 120;

pub struct Hands {
    keyboard: VirtualDevice,
    pointer: VirtualDevice,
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
                turned: [0; 2],
            })
        };
        make().map_err(|error| format!("this computer takes no keyboard: {error}"))
    }

    pub async fn act(&mut self, input: Input, displays: &[Display]) -> Result<(), String> {
        let failed = |error: std::io::Error| format!("this computer takes no more input: {error}");
        match input {
            Input::Key { code, down } => {
                if let Some(key) = keys::key(code) {
                    self.keyboard.emit(&[press(key, down)]).map_err(failed)?;
                }
            }
            Input::Tap { code } => {
                if let Some(key) = keys::key(code) {
                    self.tap(&[], key).map_err(failed)?;
                }
            }
            Input::Text(text) => {
                // Asked for each time, since the computer's user can change it.
                let layout = keys::layout();
                for character in text.chars() {
                    if let Some((held, key)) = layout.get(&character) {
                        // Pressed and let go with nothing awaited between, so that none is left down where
                        // the text is cut short.
                        self.tap(held, *key).map_err(failed)?;
                        tokio::time::sleep(BETWEEN).await;
                    }
                }
            }
            Input::Move(at) => {
                if let Some(place) = place(&at, displays) {
                    self.pointer.emit(&place).map_err(failed)?;
                }
            }
            Input::Button { at, button, down } => {
                // A button that is let go is let go wherever it is.
                let place = place(&at, displays);
                if place.is_some() || !down {
                    let pressed = press(code(button).code(), down);
                    let events: Vec<_> = place.into_iter().flatten().chain([pressed]).collect();
                    self.pointer.emit(&events).map_err(failed)?;
                }
            }
            Input::Scroll { at, across, along } => {
                if let Some(place) = place(&at, displays) {
                    let events: Vec<_> =
                        place.into_iter().chain(self.turn(across, along)).collect();
                    self.pointer.emit(&events).map_err(failed)?;
                }
            }
        }
        Ok(())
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

/// Where a point is, as the pointer says it, or none if it is not on a display.
fn place(at: &Point, displays: &[Display]) -> Option<[InputEvent; 2]> {
    let display = displays.iter().find(|display| display.name == at.display)?;
    let (width, height) = *display.size.as_ref().ok()?;
    if at.x >= width || at.y >= height {
        return None;
    }
    // The middle of the pixel, so that it is the same one once the computer has scaled it back.
    let part = |at: u64, of: u64| ((2 * at + 1) * FAR / (2 * of)) as i32;
    let axis =
        |axis: AbsoluteAxisCode, value| InputEvent::new(EventType::ABSOLUTE.0, axis.0, value);
    Some([
        axis(AbsoluteAxisCode::ABS_X, part(at.x, width)),
        axis(AbsoluteAxisCode::ABS_Y, part(at.y, height)),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_point_is_the_pixel_it_was() {
        let displays = [Display {
            name: "main".to_owned(),
            label: String::new(),
            size: Ok((3840, 2160)),
        }];
        let at = |x, y| Point {
            display: "main".to_owned(),
            x,
            y,
        };
        for (x, y) in [(0, 0), (1, 1), (1919, 1079), (3839, 2159)] {
            let [across, down] = place(&at(x, y), &displays).expect("on the display");
            let back = |event: InputEvent, of: u64| event.value() as u64 * of / FAR;
            assert_eq!((back(across, 3840), back(down, 2160)), (x, y));
        }
        assert!(place(&at(3840, 0), &displays).is_none());
        assert!(place(&at(0, 0), &[]).is_none());
    }
}
