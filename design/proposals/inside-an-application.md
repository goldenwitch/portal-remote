<!-- SPDX-License-Identifier: BUSL-1.1 -->
# Proposal: Portal Remote inside an application

An application connects two computers with Portal, and Portal Remote adds seeing and using one from the other, over
the same session. The **shown** side runs on the computer whose screen it is, and the **viewer** side on the other.
[The journeys](../README.md) say what people do with it.

## Who does what

| | The application | Portal Remote |
| --- | --- | --- |
| Connecting | finds the other computer, starts each session, and ends it | runs over the session it is given |
| The screen | places each display on its page | draws the display, with zoom, and takes keyboard, pointer and touch there |
| Failures | words what the person reads | gives the reason as a value |
| The computer shown | carries the drivers its displays and input need | reads the displays, and presses the keys |

## The contract

Portal Remote's conversations are in a contract of its own, `remote.contract`, with the sides `viewer` and `shown`.

- A session carries one contract, so the application's build merges `remote.contract` into its own. Portal Contracts
  does the merging: the application says which of its sides is the viewer, and a name in both is refused.
- Names are shared across a contract, so each kind in `remote.contract` starts with `remote_`, and each message with
  `Remote`.
- The application orders the merged kinds with `precede`. Keys and pointer movements go ahead of its large transfers,
  so that typing isn't held up by a file.
- An application with no conversations of its own runs `remote.contract` as it is.

A community's hash covers its contract. An application that takes a changed `remote.contract` has to mint its community
and keys again.

## A session

- The application starts its side of the session, and attaches Portal Remote to it.
- When the application detaches Portal Remote, Portal Remote MUST end its own conversations. A side can't close a
  session while conversations are open.
- When a session ends, for any reason, the shown side MUST release each key and button it is holding down. The viewer
  keeps the last picture, shown as out of date, until it is attached to another session.

## The screen on a page

Portal Remote gives the application an element for its page, one for each display. The element takes and gives
messages, and the application carries them between its page and its program. The application may already have a way to
do that, with its own rules about who may connect.

## Where displays come from

A **source** gives the shown side its displays and their pictures, and presses the keys. There is one for each kind of
system: Linux with no desktop, a Windows desktop, and an Ubuntu desktop. The shown side MUST work with a source that:

- takes time to open, as while a person is asked for permission, or refuses
- stops being allowed while in use
- gains, loses or resizes a display
- sends a picture when something changes, or has to be asked for one

Correcting a skewed or miscolored picture belongs to the source for Linux with no desktop, which has to work out how
the picture is laid out.
