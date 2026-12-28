// SPDX-License-Identifier: BUSL-1.1
//! Two real portals, over a network in memory.

use contracts_behaviors::Contracted;
use contracts_behaviors::testing::within;
use portal::Portal;
use portal_dropspot::testing::{Community, settings};
use portal_remote::{Viewer, remote, shown};

use crate::support::{Computer, image, is, key, until};

#[tokio::test(start_paused = true)]
async fn a_display_is_seen_and_a_key_pressed_over_a_portal() {
    let mut settings = settings(2);
    settings.extensions = contracts_portal::extensions(&remote::contract());
    let community = Community::in_memory(settings).expect("a community");
    let (one, other) = (community.portal(), community.portal());
    let (one, other) = tokio::join!(
        Contracted::start(one.expect("a portal"), remote::viewer::SIDE),
        Contracted::start(other.expect("a portal"), remote::shown::SIDE),
    );

    let computer = Computer::new();
    let (bindings, sharing) = shown(computer.clone());
    let _showing = bindings.run(other.expect("a side")).expect("bindings");
    sharing.allow();
    let viewer = Viewer::<Portal>::new();
    let viewing = Viewer::<Portal>::bindings().run(one.expect("a side"));
    viewer.join(viewing.expect("bindings").kinds());

    let mut picture = viewer.picture("main");
    until(&mut picture, |latest| is(latest, &image(100, 70, 1))).await;
    let hands = within(viewer.hands()).await.expect("let in");
    let pressed = hands.send(key(4, true)).expect("sent");
    within(pressed.arrived()).await.expect("arrived");
    assert_eq!(computer.done(), [key(4, true)]);
}
