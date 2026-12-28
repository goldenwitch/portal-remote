<!-- SPDX-License-Identifier: BUSL-1.1 -->
# Proposal: Portal Remote inside an application

An application connects two computers with Portal, and Portal Remote adds seeing and using one from the other, over
the same session. The **shown** side runs on the computer whose screen it is, and the **viewer** side on the other.
[The journeys](../README.md) say what people do with it.

## Who does what

| | The application | Portal Remote |
| --- | --- | --- |
| Connecting | finds the other computer, starts each session and ends it | runs over the session it is given |
| Letting someone in | asks, shows that they are in, and stops them | stops when the application says so |
| The screen | places each display on its page | draws the display, and takes keyboard, pointer and touch there |
| Failures | words what the person reads | gives the reason as a value |
| The computer shown | carries the drivers its displays and input need | reads the displays, and presses the keys |

## The contract

Portal Remote's conversations are in a contract of its own, `remote.contract`, with the sides `viewer` and `shown`. The
application's contract includes it, as Portal Contracts proposes in
[A contract includes another](https://github.com/goldenwitch/portal-contracts/blob/main/proposals/including-a-contract.md).
An application with no conversations of its own runs `remote.contract` as it is.

The application ranks `remote.input` above its large transfers with `precede`, which keeps room for keys and pointer
movements while a transfer is waiting.

## A session

- The application passes Portal Remote's bindings with its own as it starts its side of a session. Showing a display
  starts and stops after that, as often as the person likes.
- While a display is shown, each side MUST send something at least every half second. The other side can then tell a
  quiet screen from a lost connection, which Portal may take much longer to report.
- When the shown side has heard nothing for two seconds, or the session ends, it MUST release each key and button it is
  holding down.
- When the viewer has heard nothing for two seconds, or the session ends, it MUST show its last picture as out of date.
- When the application is ending the session, Portal Remote MUST end its own conversations. A side can't close a session
  while conversations are open.

## The viewer

The viewer is a Rust interface: list the displays, take a display's latest picture, send keys, pointer movements and
clicks, and learn whether they arrived. A script uses it directly. Several users of one viewer share each display, so a
script can work beside a person.

For a page, Portal Remote gives an element that draws one display, zooms, and takes input:

- The application can place several for one display, such as a large one and a miniature, and make any of them for
  viewing alone.
- The element takes and gives messages, and the application carries them between its page and its program, by the
  connection it already has.
- The application says which keys give the keyboard back to its page.

## Where displays come from

A **source** gives the shown side its displays and their pictures, and presses the keys. There is one for each kind of
system: Linux with no desktop, a Windows desktop, and an Ubuntu desktop. The shown side MUST work with a source that:

- takes time to open, as while a person is asked for permission, or refuses
- stops being allowed while in use
- gains, loses or resizes a display
- sends a picture when something changes, or has to be asked for one

The source for Linux with no desktop has to work out how a picture is laid out, and can get it wrong. The viewer can send
it a corrected layout, which `remote.contract` carries, and the application draws the controls for that.
