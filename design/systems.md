<!-- SPDX-License-Identifier: BUSL-1.1 -->
# What a computer has to do to be shown

A **system** gives the shown side its displays and their pictures, and does its inputs. It is the
[`System`](../src/system.rs) trait. There is to be one for Linux with no desktop, one for a Windows desktop, and one for
an Ubuntu desktop, each with a [document of its own](documents.md#to-write). An application can write another. The tests
have [one that is made up](../tests/all/support.rs).

## Displays

- A system tells the displays it has, and each change to them. One that can't be shown is told too, with why, so that a
  person can tell it from a computer with no display.
- A display SHOULD keep its name when others come and go, and when the computer restarts. The viewer finds a picture again
  by it.

## Pictures

- Opening a display can take as long as a person takes to allow it, and can be refused, with why.
- A system that is told when the display changes waits for that. One that isn't looks again after a while.
- A picture is asked for only when it can be sent, so a system reads the display then, and doesn't keep pictures waiting.
- Reading can stop being possible while a display is shown. That ends the picture, with why.
- Dropping the capture ends the reading.

## Inputs

- A key is the one in that place on a keyboard, whatever is printed on it, which suits shortcuts and games. Text is what was
  typed, whatever keyboard either computer has. A system does both.
- What a system has no way to do, such as press a key it doesn't have, does nothing. It fails only when no input can be done
  any more, which ends the control.
- One input is done at a time. A system SHOULD do each promptly: while one is under way, a stop can't release the keys held.

## Layouts

Linux with no desktop has to work out how a display's pixels lie in memory, and can get it wrong, so that the picture is
skewed or its colors are. Such a system tells the layout it uses, and takes a corrected one, from then on and for everyone.
A size or a stride the display has no room for is refused, with why. The application draws the controls for it. A system
whose layouts are certain leaves this out.
