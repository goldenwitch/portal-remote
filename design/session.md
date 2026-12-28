<!-- SPDX-License-Identifier: BUSL-1.1 -->
# The rules of a session

What each side does over [`remote.contract`](../remote.contract), which says who may send what, and when.
[The vocabulary](vocabulary.md) defines the words. Each rule names the journeys' outcome it is there for, and
[the tests](../tests/all) hold the code to it.

## Hearing from each other

Portal finds a lost peer again by itself, and says it is gone only once that fails, which can take a minute or more.
People need to know sooner.

- While it has joined a session, the viewer MUST keep an `alive` conversation open, and send `Here` half a second after
  each answer. The shown side MUST answer each `Here` at once.
- A side that has heard nothing of the other in `alive` for two seconds MUST treat it as quiet. The viewer counts from
  its last answer, and the shown side from the last `Here`.

Each `Here` waits for the answer to the one before, so an outage leaves at most one on its way, and none arrive in a
burst after it. This runs whether or not a display is shown, so a script that only types keeps its keys. A round trip
longer than a second and a half looks like an outage. Both times are a first guess.

## Being let in

- The shown side MUST NOT tell the displays, read a picture, or do an input until its application allows it. What the
  viewer asks for before then waits for the answer.
- Once its application stops the sharing, the shown side MUST read no more pictures and do no more inputs, and MUST
  release each key and button held down, without waiting for the viewer or the connection. It MUST tell the viewer why.
- A stop lasts for the rest of the session.

*For:* after they stopped me, I could no longer see or use their computer.

## Pictures

- The shown side reads a display when the viewer has room for more of its picture, so a slow connection gets fewer
  pictures, and not older ones.
- At `Drawn`, the viewer's picture MUST be exactly what was read. Only the tiles that changed are sent.
- The viewer MUST NOT give out part of a picture.
- A picture is current while its conversation is open and the shown side is not quiet. The viewer MUST say when it is not,
  and keeps the last one.
- A size of more than 67,108,864 pixels, or a tile that isn't one of the picture's, ends the conversation.

*For:* once the display stopped changing, my picture of it was exact; and I could tell when the picture I was looking at
was out of date.

## Inputs

- The viewer asks for `control`, and once the shown side is `Taking`, sends its inputs in an `input` with the same number.
- The shown side does them in order, and says how many it has done. That is how the viewer knows that one arrived.
- When the viewer is quiet, or the control ends for any other reason, the shown side MUST release each key and button held
  down, and MUST NOT do any input of that control that arrives later. It then says `Stopped`, with why.
- While the shown side is quiet, the viewer MUST refuse inputs, other than letting go of a key or button.
- Users share a control. A key or button goes down with the first to press it, and comes up once none hold it.

**Why late inputs are dropped.** Portal keeps what was sent during an outage, and delivers it when the connection returns.
That is right for a file, and wrong for a click, which was made on a picture that is no longer there. So an outage of two
seconds or more ends the control, and the viewer is told which inputs were not confirmed. A shorter one loses nothing.

The shown side ignores them, and does not cancel the `input`, since Portal Contracts gives the side that takes a
conversation no way to cancel it while the other side is the one to send.

*For:* a key or button I was holding as the connection dropped didn't stay pressed; and I could tell whether what I typed
had arrived.

## Ending

Portal Remote's conversations stay open until someone ends them, and a session can't finish while a conversation is open.
Nothing tells a library that its application is closing the session, so the application says so first.

- When its application leaves, a viewer MUST cancel each of its conversations.
- When its application leaves, the shown side MUST end each of its own, and answer the next `Here` with `Leaving`. The
  viewer MUST then end the rest.

Either one is enough for both sides.

## Not settled

- **Being let in again** in the same session, after a stop. The viewer would need to be told that it can ask.
- **A picture just after an outage.** The first answer in `alive` can arrive before what was already on its way of the
  picture, which is then called current for a moment while it is older.
- **A drag cut off by an outage** lets go of the button wherever the pointer was, which can drop something there. Holding on
  would leave it pressed, which is worse.
- **Pictures on a slow connection.** Every one is exact, which is costly for video. Sending a rougher one first, and the
  exact one once the display is still, would change `remote.contract`.
