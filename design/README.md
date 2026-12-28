<!-- SPDX-License-Identifier: BUSL-1.1 -->
# Design

> **Use another computer as if you were sitting at it.** See its screen, and use your own keyboard
> and mouse on it, wherever the two computers are.

The **host** is the computer being used from elsewhere. The **viewer** is where the person using it
sits. The two find each other and connect through [Portal](https://github.com/goldenwitch/portal), so
the host needs no public address and no open door for strangers to knock on.

## What it should feel like

- **Typing and pointing feel direct.** What the person does shows on the screen soon enough that they
  don't wait for it. On a poor network, an old picture is skipped to show the latest one.
- **Text is sharp.** Most of what people do on another computer is read and type. A screen that is
  still is shown exactly as it is, and a moving one may lose detail until it settles.
- **The keyboard is theirs.** A key does on the host what it does on the person's own keyboard, in
  their own layout, and shortcuts work. Where the viewer's own system keeps a key, there is another way
  to send it.
- **A click lands where they point,** however the picture is scaled. On a touch screen, a tap is a
  click.
- **They can get out.** One key gives the keyboard back to the viewer, and it is not one that programs
  on the host need.
- **Copying works between the two.** Text copied on one can be pasted on the other.
- **Several displays are several displays.** The person sees one or more of them, as they choose.

## Letting someone in

Whoever is let in can do whatever a person at the host can. So the host's side decides who that is, and
can change its mind.

- **For now:** someone at the host lets a viewer in, and it ends when either of them ends it. This is
  for help from another person.
- **To stay:** at the host, a viewer is given access that lasts, so that its owner can reach it with no
  one there. The host lists who has it, and each can be removed.
- Each viewer has a key of its own. Removing one leaves the others as they are.
- While someone is connected, the host's screen says so, and a person there can end it at once.
- An application that has its own way to let someone in, as Portal Rescue does with its stick, brings
  that instead.

## When something goes wrong

- **The connection drops.** Every key and button held is let go on the host, so nothing goes on being
  pressed. The viewer keeps the last picture, marked as old, and picks up again when the host is back.
- **The host cannot show a screen,** such as one its system protects. The viewer says which it is, and
  what the person can do, rather than show black.
- **Two viewers are connected.** Both see the screen, and each sees that the other is there.
- **A shortcut would harm the host,** as Ctrl+Alt+Del can restart Linux at once. It reaches programs
  that ask for it, and does not restart the host unasked.

## The parts

- **The contract** ([Portal Contracts](https://github.com/goldenwitch/portal-contracts)) says what a
  host and a viewer say to each other: which displays there are, the picture, the pointer and keys, and
  what is copied. It knows nothing of any one system.
- **The host** runs its side over two things each system provides: somewhere to read the picture from,
  and somewhere to put keys and pointer movements. Adding a system means writing those two.
- **The viewer** keeps what the host shows, and turns it into something to draw. A part for a web page
  draws it and takes the keyboard, mouse and touch, so that an application can put it on a page of its
  own.

| Host | Picture | Keys and pointer |
| --- | --- | --- |
| Linux with no desktop, as Portal Rescue runs | the display's own memory | a virtual keyboard and mouse in the kernel |
| Windows | the system's screen capture | the system's input calls; its sign-in and permission screens need a service |
| A Linux desktop, such as Ubuntu's | the desktop's screen sharing | the same, once a person there has allowed it |

Pictures of a still screen and of a moving one are different problems. A still one is sent as the parts
that changed, exactly. A moving one is sent as video.

## Staying responsive

Two computers often have more than one way to reach each other: a cable and Wi-Fi, IPv4 and IPv6, a home
network and a phone's. Remote uses them together, over QUIC's multipath extension
([RFC 10069](https://www.rfc-editor.org/rfc/rfc10069.html)), and sends each thing the way that suits it:

- **Keys and pointer movements go by every path,** and the first copy to arrive counts. They are small,
  so sending them twice costs little, and one bad path doesn't hold up typing.
- **The picture is in layers.** A rough version of what changed goes by the quickest path, so that the
  person sees something at once. What makes it sharp follows by whichever path has room.
- **What is out of date is dropped.** A picture that a later one replaces is not sent again when it is
  lost.
- **A path that fails is not a dropped connection.** Pulling out the cable leaves the session on Wi-Fi,
  with the picture less sharp for a moment.
- **With one path,** the same choices hold in their order: keys first, then the rough picture, then the
  rest.

This rests on Portal holding a session over several paths.

## How Portal Rescue uses it

Portal Rescue uses the host on the computer being rescued, and puts the viewer on its page. Remote has
a contract and a session of its own, beside rescue's: rescue passes over the key for it, once its own
session has let the operator in. Each can then change without the other.

Rescue's console is not part of this. It is text, for the keyboard alone, and works where there is no
screen to see or no one who can see it.

Once a rescued computer runs its own system again, the same viewer can use it, if Remote is installed
there.
