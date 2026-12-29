<!-- SPDX-License-Identifier: BUSL-1.1 -->
# What carries what

Portal Remote is one layer among several, here with [Portal Rescue](https://github.com/goldenwitch/portal-rescue) as the
application. The last two columns say what each layer does when the connection between the computers is lost, and which of them time
it. Portal alone does, and the layers above act on what it says.

![The layers from the page to the network, what passes at each, and what each does when the connection is lost](stack.svg)

- **A conversation outlives a link, and not a session.** Portal sends again what was not acknowledged, so a conversation goes on after
  a lost link as if nothing had happened. Whether it should have is for the layer that knows what the bytes mean.
- **A viewer outlives a session.** So does a picture that someone keeps.
- **The page is on a connection of its own,** which no layer below the application can see.

Each layer's own rules are in [Portal's specification](https://github.com/goldenwitch/portal/blob/main/spec/index.md),
[Portal Contracts'](https://github.com/goldenwitch/portal-contracts/blob/main/spec/index.md), and
[what each side does in a session](session.md).
