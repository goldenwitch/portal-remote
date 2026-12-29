<!-- SPDX-License-Identifier: BUSL-1.1 -->
# Portal Remote inside an application

An application connects two computers with Portal, and Portal Remote adds seeing and using one from the other, over the same
session: one computer that is shown, and one that views it. [The vocabulary](vocabulary.md) defines the words.

| | The application | Portal Remote |
| --- | --- | --- |
| Connecting | finds the other computer, starts each session and ends it | runs over the session it is given |
| Letting someone in | asks the person there, shows that someone is in, and stops them | sends pictures and does inputs only between being told to start and to stop |
| The screen | draws each picture on its page, and passes on what the person there does | keeps the pictures up to date, and does the inputs on the computer shown |
| Failures | words what the person reads | gives what went wrong as a kind, with a sentence of detail where the computer gave one |
| The computer shown | carries the drivers its displays and input need | reads the displays and does the inputs, through a [`System`](../src/system.rs) the application gives it |

## Include the contract

The application's contract
[includes](https://github.com/goldenwitch/portal-contracts/blob/main/docs/notation.md#including-a-contract)
[`remote.contract`](../remote.contract). In Portal Rescue's, where the desk is the viewer:

```text
include remote desk viewer
precede remote.control write_image
precede remote.input write_image
```

```rust
contracts_build::Build::new("rescue.contract")
    .include("remote", "::portal_remote::remote")
    .compile()
```

The application SHOULD rank these two above each of its kinds that sends a lot at once, as `write_image` does. While such a transfer
waits for the other computer to take it, it can otherwise fill the session's window, and keys and clicks wait behind it. Each of the two
takes one `stream_window_bytes` of the community's `session_window_bytes`, and an application's side
doesn't start in a community without that room.

The whole contract is in the community's manifest, so a new version of Portal Remote that changes `remote.contract` means minting the
community again. An application with no conversations of its own uses `remote.contract` as its contract.

## On the computer shown

For each session:

```rust
let connection = Connection::of(portal.state());
let side = Contracted::start(portal, rescue::machine::SIDE).await?;
let (remote, sharing) = portal_remote::shown(system.clone(), connection);
let running = rescue::machine::Bindings { write_image: .., remote }.run(side)?;

sharing.allow();                     // when the person there agrees, or at once if no one has to
sharing.stop("You were stopped.");   // when they change their mind
sharing.leave("Restarting.");        // before closing the side
sharing.released().await;            // before the program exits, so that no key is left down
```

`system` is a [`System`](../src/system.rs) for the kind of computer it is, and all that differs between one kind and another.
[`linux::Linux`](../src/linux.rs) is for a Linux computer that shows its console, such as Portal Rescue's, and needs root. There a mouse
selects and pastes text, or clicks in a program that asks the console for one. Another kind, such as a desktop, needs a `System` of its
own, and nothing on the viewer's side changes.

The viewer waits until `allow`, `stop` or `leave`. The application's own conversations don't. Dropping `sharing` does what `leave` does, so keep it for as long as the viewer
may be in.

## On the other computer

One `Viewer` serves every session with that computer in turn:

```rust
let viewer = Viewer::new();

// For each session:
let connection = Connection::of(portal.state());
let side = Contracted::start(portal, rescue::desk::SIDE).await?;
let running = rescue::desk::Bindings { write_image: .., remote: Viewer::<Portal>::bindings() }.run(side)?;
viewer.join(running.remote.clone(), connection);

viewer.leave();                      // before closing the side
```

A picture that is kept is shown again in the next session, once the viewer is let in.

```rust
viewer.ready().await?;               // once the computer takes inputs
viewer.send(Input::Tap { code: 4 })?.arrived().await?;
viewer.release();                    // lets go of what is held down
```

`arrived` says whether the computer did an input, and if not, why. While the connection is lost nothing can be sent, and what was sent
before may not have been done. Once it is back the computer takes inputs again with nothing held down, so a script SHOULD stop at the
first input that didn't arrive. An input is refused as `Behind` while the computer has 256 yet to do. The
application SHOULD then say that the computer isn't answering, since keys left out of what someone types make it something else.

## With a page

A page is reached over the application's own connection, which can break while the session goes on, as when a phone sleeps.
Portal Remote can't see that connection. `Image::changed` gives the parts of a picture that differ from the one the page has, and
`Image::tile` each of them, compressed, for the page to draw. The application MUST call `viewer.release()` when the page
closes, or when it finds that it can't reach it, so that no key is left down.
