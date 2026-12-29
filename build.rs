// SPDX-License-Identifier: BUSL-1.1
//! Generates the typed bindings of `remote.contract`, and publishes it for an application's contract
//! to include.

fn main() {
    if let Err(error) = contracts_build::compile("remote.contract") {
        panic!("{error}");
    }
}
