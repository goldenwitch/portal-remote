<!-- SPDX-License-Identifier: BUSL-1.1 -->
# What each side does in a session

A viewer sees another computer's displays and uses its keyboard and pointer. The shown side runs on that computer. The two
talk over one Portal session, in the conversations of [`remote.contract`](../remote.contract), whose comments say what each
message carries. This says when each side sends them, and what it does about the ones it receives.

The viewer opens every conversation. As it takes up a session it opens `alive` and `displays`. It opens a `picture` for each
display its users look at, and `control` and then `input` when one of them wants to use the computer.
[The vocabulary](vocabulary.md) defines the words.

## Letting the viewer in

The shown side's application decides, for each session, whether the viewer is let in.

- Until it decides, the shown side MUST leave `Look`, `Show`, `Control`, `Ask` and `Correct` unanswered. It answers `Here`.
- If it refuses, the shown side MUST answer `Look` with `Gone` and each of the others with `Refused`, with the application's
  reason.
- When it stops a viewer it had let in, the shown side MUST:
  - do no more inputs, cut short the one being done, and release each key and button that is held down, whether or not the connection works
  - read no more displays
  - end `displays` and each `picture` with `Gone`, and `control` with `Stopped`, with the application's reason

After refusing or stopping a viewer, the application can't let it in again in that session.

## Noticing an outage

Portal reconnects a session by itself, and reports it ended only after its community's `rejoin_budget_seconds`. A person needs
to know sooner.

- The viewer MUST send `Here` in `alive`, and again half a second after each answer.
- The shown side MUST answer each `Here` with `Heard`, or with `Leaving` once its application is ending the session.
- For the viewer, an outage starts when a `Here` has had no `Heard` for two seconds, and ends at the next `Heard`.
- For the shown side, it starts two seconds after the last `Here`, or after it sent `Taking` if that was later.

Each `Here` waits for the answer to the last, so at most one is delayed by an outage. A round trip of a second and a half or
more is taken for an outage.

## Pictures

- After `Sized`, the shown side MUST send every tile, and then `Drawn`. After that it sends the tiles that differ from the last
  reading, then `Drawn`, each time the display changes.
- It MUST read the display when it can send more of the picture, and not before. A slow connection then gets fewer pictures,
  each of them recent.
- The viewer MUST give its users only whole pictures, as they are at a `Drawn`.
- The viewer MUST cancel a `picture` whose `Sized` is empty or more than 67,108,864 pixels, or whose `Tile` isn't one of that
  picture's tiles.

A picture is **current** while its users can take it for what the display shows. Older pictures can still be arriving after an
outage, so its end isn't enough to tell:

- The viewer MUST count its outages in the session, and send the count in each `Here`.
- When the count rises, the shown side MUST send `Caught` with it in each open `picture`. In a `picture` it opens once the count isn't
  0, it MUST send `Caught` with the count too.
- The viewer MUST tell its users that a picture is out of date before its first `Drawn`, once its conversation has ended, and from
  the start of an outage until a `Caught` with the present count. It keeps the last picture for them.

## Inputs

- The viewer opens `control` with a number it hasn't used in the session, and after `Taking` opens `input` with the same number.
- The shown side MUST do that `input`'s messages in order, each once the one before it is done, and MUST send `Took` as it does
  them. That is how the viewer knows an input arrived. `Took` MAY count several at once.
- The shown side ends a control when its application stops the viewer, at an outage, when its system can do no more inputs, and
  when `control` or `input` ends. It MUST then release each key and button held down, do none of that `input`'s later messages,
  and send `Stopped` if `control` is still open.
- During an outage, the viewer MUST refuse its users' inputs, except for releasing a key or button.

The connection delivers inputs sent just before an outage once it is over. They were meant for a picture that is no longer there,
so they aren't done, and the viewer tells the users that sent them. A mouse button held at an outage is released where the pointer
last was.

Users share a control. The viewer MUST send a key or button as pressed when the first user presses it, and as released when the last
user holding it releases it or leaves. It sends `Done` when the last user leaves.

## Ending

A session can't finish while a conversation is open, and Portal Contracts doesn't tell Portal Remote that the application is closing
it. Each application therefore tells its own side first. One of the two is enough:

- **The viewer** MUST cancel its conversations.
- **The shown side** MUST do as when it stops the viewer, and answer the next `Here` with `Leaving`. The viewer MUST then cancel
  the conversations still open.
