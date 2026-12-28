# Portal Remote

Use another computer as if you were sitting at it: see its screen, and use your own keyboard and mouse
on it. The two computers connect through [Portal](https://github.com/goldenwitch/portal), so the one
you reach needs no public address.

Portal Remote is a library, for applications that show one computer on another.
[Portal Rescue](https://github.com/goldenwitch/portal-rescue) is one.

[The design](design/README.md) says what it should be like to use, how someone is let in, and what the
parts are.

## Develop it

You need the current stable Rust.

```sh
cargo test --all-targets
cargo clippy --all-targets -- -D warnings
ci/spdx.sh
```

CI runs these on Linux and Windows.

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
