// SPDX-License-Identifier: BUSL-1.1
//! Two real portals, over a network in memory, and what Portal says of their connection.

use contracts_behaviors::Contracted;
use contracts_behaviors::testing::within;
use portal::Portal;
use portal_dropspot::testing::{Community, settings};
use portal_remote::{Connection, NotSent, NotTaken, Presence, Viewer, remote, shown};

use crate::support::{Computer, image, is, key, ready, until};

#[tokio::test(start_paused = true)]
async fn a_display_is_seen_and_a_key_pressed_over_a_portal() {
    let mut settings = settings(2);
    settings.extensions = contracts_portal::extensions(&remote::contract());
    settings.session = contracts_portal::session(&remote::contract(), settings.session);
    let community = Community::in_memory(settings).expect("a community");
    let (one, other) = (community.portal(), community.portal());
    let (one, other) = (one.expect("a portal"), other.expect("a portal"));
    let (to_viewer, to_shown) = (Connection::of(one.state()), Connection::of(other.state()));
    let (one, other) = tokio::join!(
        Contracted::start(one, remote::viewer::SIDE),
        Contracted::start(other, remote::shown::SIDE),
    );

    let computer = Computer::new();
    let (bindings, sharing) = shown(computer.clone(), to_shown);
    let _showing = bindings.run(other.expect("a side")).expect("bindings");
    sharing.allow();
    let viewer = Viewer::<Portal>::new();
    let viewing = Viewer::<Portal>::bindings().run(one.expect("a side"));
    let viewing = viewing.expect("bindings");
    viewer.join(viewing.kinds(), to_viewer);

    let mut picture = viewer.picture("main");
    until(&mut picture, |latest| is(latest, &image(100, 70, 1))).await;
    ready(&viewer).await;
    let pressed = viewer.send(key(4, true)).expect("sent");
    within(pressed.arrived()).await.expect("arrived");
    assert_eq!(computer.done(), [key(4, true)]);

    // Portal loses the connection, and finds it again.
    computer.show("main", image(100, 70, 2));
    let severed = viewing.side().session().sever_tunnels().await;
    assert!(severed > 0);
    let mut presence = viewer.presence();
    let lost = presence.wait_for(|now| *now == Presence::Lost);
    within(lost).await.expect("the loss is told");
    until(&mut picture, |latest| is(latest, &image(100, 70, 2))).await;
    assert_eq!(*presence.borrow(), Presence::Here);
    assert_eq!(computer.done(), [key(4, false)]);
    assert_eq!(
        viewer.send(key(5, true)).err(),
        Some(NotSent::NotTaken(NotTaken::Lost))
    );
    ready(&viewer).await;
    let pressed = viewer.send(key(5, true)).expect("sent");
    within(pressed.arrived()).await.expect("arrived");
}
