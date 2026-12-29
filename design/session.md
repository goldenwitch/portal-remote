<!-- SPDX-License-Identifier: BUSL-1.1 -->
# What each side does in a session

A viewer sees another computer's displays and uses its keyboard and pointer. The shown side runs on that computer. The two
talk over one Portal session, in the conversations of [`remote.contract`](../remote.contract), whose comments say what each
message carries. This says when each side sends them, and what it does about the ones it receives.

The viewer opens every conversation. As it takes up a session it opens `displays`. It opens a `picture` for each display its users
look at, and `control` and then `input` when one of them wants to use the computer. [The vocabulary](vocabulary.md) defines the
words.

## Letting the viewer in

The shown side's application decides, for each session, whether the viewer is let in.

- Until it decides, the shown side MUST leave `Look`, `Show`, `Control`, `Ask` and `Correct` unanswered.
- If it refuses, the shown side MUST answer `Look` with `Gone` and each of the others with `Refused`, with the application's
  reason.
- When it stops a viewer it had let in, the shown side MUST:
  - do no more inputs, cut short the one being done, and release each key and button that is held down, whether or not the connection works
  - read no more displays
  - end `displays` and each `picture` with `Gone`, and `control` with `Stopped`, with the application's reason

After refusing or stopping a viewer, the application can't let it in again in that session.

## Losing the connection

Portal notices that a connection is lost once nothing has arrived for its community's `idle_timeout_seconds`, says so on each computer,
and looks for the other. When it finds it, it delivers what was sent before the loss and hadn't arrived. For a click or a picture that is
too late, so each side acts when its own Portal says that the connection is lost. Neither side times the other.

- The shown side MUST end the control, as [below](#inputs).
- The viewer MUST cancel each `picture`, `control` and `input`, and tell its users that the pictures are out of date.
- Once its Portal says that the connection is back, the viewer opens a new `picture` for each display its users still look at.

A connection can be lost and found again before a side looks. It MUST act on that loss too, so it counts losses rather than asking
whether the connection is up.

The two computers don't notice at the same moment. If the viewer's notices, and finds the other again, before the shown side's does, an
input sent just before the loss can still be done.

## Pictures

- After `Sized`, the shown side MUST send every tile, and then `Drawn`.
- After each `Next`, it MUST wait until the display differs from what it last sent, and then send the tiles that differ, and `Drawn`. It
  reads the display after the `Next`, so that a slow connection gets fewer pictures and not older ones.
- The viewer MUST send `Next` once its users have been given the picture before. There is then at most one picture on its way.
- When a display changes size, the shown side MUST send `Sized` and then every tile.
- When a display shows nothing, its picture is black. It goes on when the display shows something again.
- When a display can't be read any more, such as one that is unplugged, the shown side MUST send `Gone`. A user who wants it again asks
  again.
- The viewer MUST give its users only whole pictures, as they are at a `Drawn`.
- The viewer MUST cancel a `picture` whose `Sized` is empty or more than 67,108,864 pixels, or that has more tiles before a `Drawn` than
  the picture is cut into, or one that isn't a tile of it.

The viewer MUST tell its users that a picture is out of date until its first `Drawn`, and from when its conversation ends. It keeps the
last picture for them.

## Inputs

- The viewer opens `control` with a number it hasn't used in the session, and after `Taking` opens `input` with the same number.
- The shown side MUST do that `input`'s messages in order, each once the one before it is done, and MUST send `Took` once it has done them.
  That is how the viewer knows an input arrived. `Took` MAY count several at once.
- When the computer has no way to do an input, such as a key it doesn't have, a place that is not on a display, or a text with a character
  its keyboard can't type, the shown side MUST do none of it, and MUST send `Skipped` before the `Took` that counts it. A command typed with
  a character left out is another command.
- The shown side MUST type a text as it is, whatever keys are held down, since one user can hold Control while another types.
- The shown side ends a control when its application stops the viewer, when the connection is lost, when its system can do no more inputs,
  and when `control` or `input` ends. It MUST then release each key and button held down, ignore what arrives in that `input`, and, if
  `control` is still open, send the last `Took` and then `Stopped`.
- After `Stopped`, the viewer MUST cancel the `input`, and tell the users whose inputs weren't in a `Took` that they may not have been done.
  No user holds anything any more. A user who wants to go on asks again, and the viewer opens a new `control`.

Users share a control. Several can hold Shift, Control, Alt or Super. The viewer MUST send one of these as pressed when the first user
presses it, and as released when the last user holding it releases it or leaves. It MUST refuse a user any other key or button that another
user holds, since pressing it again would do nothing, and a key pressed and released at once that any user holds, since that would release it. It
sends `Done` once the last user has left and what the users sent is done.

One user MUST NOT be able to keep another from sending, however much they have sent. So the viewer counts what each user has on its way by
itself, and refuses that user more than 256 inputs or 65,536 bytes of text of it. It MUST NOT refuse a release. An input still waits for
those sent before it, whoever sent them.

A press that is `Skipped` holds nothing down, for any user. What was down before it still is. A key or button whose
release is `Skipped` is still held by the user who sent it, who can release it again. The shown side MUST let go of a button wherever
the input says it is, even where that is on no display. The viewer MUST NOT tell a user that a press was done before the press that it stands
on was.

A key held down can repeat on the shown computer, and go on doing so until a loss is noticed. So a user's keyboard SHOULD send a key that
repeats as pressed and released each time it does, and hold down only keys such as Shift and Control. A mouse button held as the connection
is lost is released where the pointer last was.

## Ending

A session can't finish while a conversation is open, and Portal Contracts doesn't tell Portal Remote that the application is closing
it. Each application therefore tells its own side first. One of the two is enough:

- **The viewer** MUST cancel its conversations.
- **The shown side** MUST do as when it stops the viewer, with `Leaving` in place of `Gone`, and of `Refused` in a `picture`. The viewer
  MUST then cancel the conversations still open, and shows its users the same pictures again in its next session with the computer.
