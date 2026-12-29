<!-- SPDX-License-Identifier: BUSL-1.1 -->
# Vocabulary

*Session* and *community* are as in
[Portal's vocabulary](https://github.com/goldenwitch/portal/blob/main/spec/vocabulary.md). *Contract*, *side*, *kind*,
*conversation*, *cancel*, *precedence*, and the key words MUST, SHOULD and MAY are as in
[Portal Contracts'](https://github.com/goldenwitch/portal-contracts/blob/main/spec/vocabulary.md).

- **Application**: the program that uses Portal Remote, with a part on each of the two computers.
- **Shown side**: the part of Portal Remote on the computer whose screen is seen. It holds the `shown` side of
  [`remote.contract`](../remote.contract).
- **Viewer**: the part of Portal Remote on the other computer. It holds the `viewer` side.
- **User**: a person or a script that sees and uses the computer through a viewer. A viewer can have several.
- **System**: the code through which the shown side reads its computer's displays and does inputs on it.
- **Display**: one of the computer's screens, known by its **name**.
- **Picture**: a display's pixels, as the viewer has them.
- **Input**: a key or button pressed or released, text typed, the pointer moved, or the wheel turned.
- **Control**: the `control` conversation, and the inputs with its number. The viewer has one at a time, which its users
  share.
- **Hands**: one user's part in a control, with the keys and buttons that user holds down.
- **Let in**: allowed by the shown side's application to see and use the computer.
- **Outage**: two seconds in which a side hears nothing in `alive`, and the time after that until it does.
