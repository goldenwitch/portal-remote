<!-- SPDX-License-Identifier: BUSL-1.1 -->
# Vocabulary

The words these documents use in a special sense. *Session*, *community* and *minting* are as in
[Portal's vocabulary](https://github.com/goldenwitch/portal/blob/main/spec/vocabulary.md), and *contract*,
*side*, *kind*, *conversation*, *cancel*, *credit* and *precedence* as in
[Portal Contracts'](https://github.com/goldenwitch/portal-contracts/blob/main/spec/vocabulary.md). MUST has the
meaning they give it.

- **Application**: the program that uses Portal Remote. It has a part on each of the two computers.
- **Shown side**: the part of Portal Remote on the computer whose screen it is, and the `shown` side of
  `remote.contract`.
- **Viewer**: the part on the other computer, and the `viewer` side. It means the program, and not the person.
- **User** of a viewer: a person at a page, or a script. One viewer can have several.
- **Display**: one of the shown computer's screens, known by its **name**.
- **Picture**: a display's pixels, as the viewer has them. It is **current** while the shown side is sending it
  and can be reached, and otherwise **out of date**.
- **System**: what the shown side needs of the computer it runs on: its displays, their pictures, and a way to
  press its keys. Portal Contracts uses *source* for something else.
- **Input**: one thing done with a keyboard or a pointer.
- **Hands**: one user's hold on the computer's keyboard and pointer.
- **Control**: the conversation in which the shown side says it is taking inputs, and which of them it has taken.
  Every user's hands share one.
- **Let in**: allowed, by the application on the shown side, to see and use the computer.
- **Quiet**: with nothing heard from the other side for two seconds.
