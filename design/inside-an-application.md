<!-- SPDX-License-Identifier: BUSL-1.1 -->
# Portal Remote inside an application

An application connects two computers with Portal, and Portal Remote adds seeing and using one from the other,
over the same session. [The vocabulary](vocabulary.md) defines the words.

## Who does what

| | The application | Portal Remote |
| --- | --- | --- |
| Connecting | finds the other computer, starts each session and ends it | runs over the session it is given |
| Letting someone in | asks the person there, shows that someone is in, and stops them | shows and presses nothing until told to, and stops at once when told to |
| The screen | places each display on its page | draws the display, and takes keyboard, pointer and touch there |
| Failures | words what the person reads | gives the reason as a value, with what the computer said |
| The computer shown | carries the drivers its displays and input need | reads the displays, and presses the keys |

## The contract

Portal Remote's conversations are in a contract of its own, [`remote.contract`](../remote.contract), with the
sides `viewer` and `shown`. The application's contract
[includes it](https://github.com/goldenwitch/portal-contracts/blob/main/docs/notation.md#including-a-contract):

```text
include remote desk viewer
precede remote.alive write_image
precede remote.control write_image
precede remote.input write_image
```

```rust
contracts_build::Build::new("rescue.contract")
    .include("remote", "::portal_remote::remote")
    .compile()
```

- An application with no conversations of its own runs `remote.contract` as it is.
- The application SHOULD rank `alive`, `control` and `input` above each of its kinds that sends much at once.
  That keeps room for them in the session window while a transfer waits. Without it, a transfer the other side is
  slow to take can hold up `alive`, and look like a lost connection.
- Precedence keeps room in the window, and not on the wire: a transfer still shares the connection with a picture.
- The three reserve one stream window each, beside what the application ranks itself, and a side refuses to start
  where the community's `session_window_bytes` has no room for them.
- A new version of Portal Remote with a changed contract gives the application a new contract, so its communities
  have to be minted again.

## The computer shown

```rust
// For each session:
let (remote, sharing) = portal_remote::shown(system.clone());
let running = rescue::machine::Bindings { write_image: .., remote }.run(side)?;

sharing.allow();                 // once the person there says so, or at once where no one needs to
sharing.stop("They stopped it"); // they are out, for the rest of this session
sharing.leave("Restarting");     // and Portal Remote's conversations end, so that the session can
```

- Until `allow`, the viewer waits: a person can take as long as they need. `stop` in place of it refuses.
- `stop` works at the shown computer, and needs nothing of the viewer or of the connection.
- Dropping `sharing` stops it, so an application that fails does not leave someone in.

## The viewer

```rust
let viewer = Viewer::new();      // once, for as long as the application wants one

// For each session:
let running = rescue::desk::Bindings { write_image: .., remote: Viewer::<Portal>::bindings() }.run(side)?;
viewer.join(running.remote.clone());
viewer.leave();                  // before closing the side
```

A viewer outlives its sessions. When the other computer restarts, the application starts a new session and joins
it, and each picture someone still holds goes on by itself. Hands do not: whoever had them asks again, since what
they were doing may no longer make sense.

- `displays()` gives the displays, and why each that can't be shown can't be. An empty list is a computer with none.
- `picture(name)` gives a display's picture. However many hold it, it is sent once. `latest()` gives the last whole
  picture, and whether it is current.
- `hands()` waits until the computer lets this viewer in, and gives one user's hold on the keyboard and pointer.
  `send` gives back an `Arrival`, which resolves once the computer has done it, or says that it may not have.
- `presence()` says whether the computer can be reached.

A script uses these directly, beside a person: each has their own hands. A click says where it is, so it lands there
even as the other moves the pointer.

## A page

The page is reached over the application's own connection, which can go while the session goes on: a tab closes, or a
phone sleeps. Portal Remote can't see that. So the application MUST give each page hands of its own, and MUST drop
them when that page is gone or has been quiet for two seconds. Dropping hands releases what they hold down. The
element for a page, when it is built, does this for the application, over messages it carries.
