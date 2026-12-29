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
- **System**: the code through which the shown side reads its computer's displays and does inputs on it. There is one for each kind of computer.
- **Display**: one of the computer's screens, known by its **name**.
- **Picture**: a display's pixels, as the viewer has them.
- **Input**: a key or button pressed or released, text typed, the pointer moved, or the wheel turned.
- **Control**: the `control` conversation, and the inputs with its number. The viewer has one at a time.
- **Hands**: the application's hold on a control, through which it sends inputs.
- **Let in**: allowed by the shown side's application to see and use the computer.
