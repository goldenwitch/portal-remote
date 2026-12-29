# Portal Remote

See another computer's screen, and use it from the device in front of you. The two computers connect
through [Portal](https://github.com/goldenwitch/portal), so the one you reach needs no public address.

Portal Remote is a library, for applications that show one computer on another over a single connection between the two.
[Portal Rescue](https://github.com/goldenwitch/portal-rescue) is one. What it needs of the computer shown is behind one interface,
[`System`](src/system.rs), so that a rescue's console and a desktop can be shown in the same way. There is one for a Linux console.

- [Inside an application](design/inside-an-application.md): how to put it to work.
- [The journeys](design/README.md): what people do with it, and how to tell that it worked.
- [What each side does in a session](design/session.md): the rules over [`remote.contract`](remote.contract).
- [What carries what](design/stack.md): a diagram of the whole stack, from the page to the network.
- [Vocabulary](design/vocabulary.md)

## Develop it

You need the current stable Rust.

```sh
cargo test --all-targets
cargo clippy --all-targets -- -D warnings
ci/spdx.sh
```

CI runs these on Linux and Windows.

`cargo bench` measures how far the viewer lags behind with both sides in one program: what typing takes to show, how old a
changing picture is, and how long a still one takes to be exact. It is what Portal Remote takes by itself, to compare
measures over a network with.

`bench/linux.py` boots virtual machines with different graphics cards, and checks that the viewer
sees exactly what each one's monitor shows, and that what it types arrives. It needs root, and says what else.

## Licensing

**Dual-license (BUSL-1.1 + Commercial):**

- **Community**: Business Source License 1.1 (BUSL-1.1) with an Additional Use Grant permitting
  Production Use if you and your affiliates made **less than 100 million US dollars** in combined gross
  revenue in the prior fiscal year. See [`LICENSE`](LICENSE).
- **Commercial/Enterprise**: available under a separate agreement. See
  [`COMMERCIAL-TERMS.md`](COMMERCIAL-TERMS.md).

*Change Date/License*: [`LICENSE`](LICENSE) specifies a Change License of **MIT** on **2030-11-28**.

Every source file opens with `SPDX-License-Identifier: BUSL-1.1`, which [`ci/spdx.sh`](ci/spdx.sh)
checks; `ci/spdx.sh --fix` adds it to new files.
