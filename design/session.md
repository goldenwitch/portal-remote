<!-- SPDX-License-Identifier: BUSL-1.1 -->
# What each side does in a session

A viewer sees another computer's displays and uses its keyboard and pointer. The shown side runs on that computer. The two
talk over one Portal session, in the conversations of [`remote.contract`](../remote.contract), whose comments say what each
message carries. This says when each side sends them, and what it does about the ones it receives.

The viewer opens every conversation. As it takes up a session it opens `displays` and `control`, and `input` once it has had `Taking`. It
opens a `picture` for each display its application shows. [The vocabulary](vocabulary.md) defines the words.

## Letting the viewer in

The shown side's application decides, for each session, whether the viewer is let in.

- Until it decides, the shown side MUST leave `Look`, `Show` and `Control` unanswered.
- If it refuses, the shown side MUST answer each of them with `Stopped`, with the application's reason.
- When it stops a viewer it had let in, the shown side MUST:
  - do no more inputs, cut short the one being done, and release each key and button that is held down, whether or not the connection works
  - read no more displays
  - end `displays`, `control` and each `picture` with `Stopped`, with the application's reason

After refusing or stopping a viewer, the application can't let it in again in that session.

## Losing the connection

Portal notices that a connection is lost once nothing has arrived for its community's `idle_timeout_seconds`, says so on each computer,
and looks for the other. When it finds it, it delivers what was sent before the loss and hadn't arrived. For a click or a picture that is
too late, so each side acts when its own Portal says that the connection is lost. Neither side times the other.

- The shown side MUST end the control, as [below](#inputs).
- The viewer MUST cancel each `picture`, `control` and `input`, and tell its application that the pictures are out of date.
- Once its Portal says that the connection is back, the viewer opens a new `control`, and a new `picture` for each display its application
  still shows.

A connection can be lost and found again before a side looks. It MUST act on that loss too, so it counts losses rather than asking
whether the connection is up.

The two computers don't notice at the same moment. If the viewer's notices, and finds the other again, before the shown side's does, an
input sent just before the loss can still be done.

## Pictures

- After `Sized`, the shown side MUST send every tile, and then `Drawn`.
- After each `Next`, it MUST wait until the display differs from what it last sent, and then send the tiles that differ, and `Drawn`. It
  reads the display after the `Next`, so that a slow connection gets fewer pictures and not older ones.
- The viewer MUST send `Next` once it has given its application the picture before. There is then at most one picture on its way.
- When a display changes size, the shown side MUST send `Sized` and then every tile.
- When a display shows nothing, its picture is black. It goes on when the display shows something again.
- When a display is there no more, such as one that is unplugged, the shown side MUST send `Gone`, and `Unreadable` when it is and can't be
  read. An application that wants it again asks again.
- The viewer MUST give its application only whole pictures, as they are at a `Drawn`.
- The viewer MUST cancel a `picture` whose `Sized` is empty or more than 33,554,432 pixels, or that has a tile twice before a `Drawn`,
  lacks one after a `Sized`, has one that isn't a tile of it, or has a `Sized` before the picture before it is `Drawn`.
- The shown side reads each display for one `picture` at a time. Another of the same display waits until that one ends.

The viewer MUST tell its application that a picture is out of date until its first `Drawn`, and from when its conversation ends. It keeps
the last picture.

## Inputs

- The viewer opens `control` with a number it hasn't used in the session, and after `Taking` opens `input` with the same number.
- The shown side MUST do that `input`'s messages in order, each once the one before it is done, and MUST send `Took` once it has done them.
  That is how the viewer knows an input arrived. `Took` MAY count several at once.
- When the computer has no way to do an input, such as a key it doesn't have, a place that is not on a display, or a text with a character
  its keyboard can't type, the shown side MUST do none of it, and MUST send `Skipped` before the `Took` that counts it. A command typed with
  a character left out is another command.
- The shown side MUST type a text as it is, whatever keys are held down, since text can be pasted while Control is.
- The shown side ends a control when its application stops the viewer, when the connection is lost, when its system can do no more inputs,
  and when `control` or `input` ends. It MUST then release each key and button held down, ignore what arrives in that `input`, and, if
  `control` is still open, send the last `Took`, and then `Stopped` in the first case and `Broken` in the others.
- After either, the viewer MUST cancel the `input`, and tell its application that the inputs that weren't in a `Took` may not have been
  done. After `Broken`, it opens a new `control`.

A press that is `Skipped` holds nothing down that wasn't. The shown side MUST NOT skip an input that lets go of what was pressed, and MUST
let go of a button wherever the input says it is, even where that is on no display.

A key held down can repeat on the shown computer, and go on doing so until a loss is noticed. So an application SHOULD send a key that
repeats as pressed and released each time it does, and hold down only keys such as Shift and Control. A mouse button held as the connection
is lost is released where the pointer last was.

## Ending

A session can't finish while a conversation is open, and Portal Contracts doesn't tell Portal Remote that the application is closing
it. Each application therefore tells its own side first. One of the two is enough:

- **The viewer** MUST cancel its conversations.
- **The shown side** MUST do as when it stops the viewer, with `Leaving` in place of `Stopped` in `displays` and each `picture`. The
  viewer MUST then cancel the conversations still open, and shows the same pictures again in its next session with the computer.
