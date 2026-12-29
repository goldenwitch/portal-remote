// SPDX-License-Identifier: BUSL-1.1
//! A computer that sends what it likes.

use contracts_behaviors::Session;
use contracts_behaviors::testing::{sides_as, within};
use contracts_behaviors::typed::{Answer, Source, stock};
use contracts_portal::memory::Memory;
use portal_remote::remote::{self, picture};
use portal_remote::{Connection, Ended, Latest, Viewer, shown};

use crate::support::{Computer, until};

/// Sends one tile for ever.
struct Endless;

impl Source<picture::Drawing> for Endless {
    fn next(&mut self) -> Answer<'_, picture::Drawing> {
        let data = tile();
        Box::pin(async move { Ok(remote::Tile { x: 0, y: 0, data }.into()) })
    }
}

/// A tile of 64 by 64 pixels, deflated.
fn tile() -> Vec<u8> {
    use std::io::Write;
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    encoder.write_all(&[7; 64 * 64 * 4]).expect("in memory");
    encoder.finish().expect("in memory")
}

/// How a picture ends that `draw` sends.
async fn ending<Q: Source<picture::Drawing>>(
    draw: impl Fn() -> Q + Send + Sync + 'static,
) -> Latest {
    let (one, other, _session) = sides_as(&remote::contract(), remote::viewer::SIDE)
        .await
        .expect("both sides");
    let (_up, connection) = Connection::new();
    let (honest, sharing) = shown(Computer::new(), connection.clone());
    let hostile = remote::shown::Bindings {
        control: honest.control,
        displays: honest.displays,
        input: honest.input,
        picture: picture::Shown::new(picture::ShownSources {
            context: |_| (),
            opening: |_, _| {
                let (width, height) = (128, 128);
                stock::once(async move { remote::Sized { width, height }.into() })
            },
            drawing: move |_, _| draw(),
        }),
    };
    let _showing = hostile.run(other).expect("bindings");
    sharing.allow();
    let viewer = joined(one, connection);
    let mut picture = viewer.picture("main");
    let latest = until(&mut picture, |latest| latest.ended.is_some()).await;
    assert!(matches!(latest.ended, Some(Ended::Misunderstood(_))));
    latest
}

fn joined(side: contracts_behaviors::Contracted<Memory>, connection: Connection) -> Viewer<Memory> {
    fn of<S: Session>(side: contracts_behaviors::Contracted<S>, up: Connection) -> Viewer<S> {
        let viewer = Viewer::new();
        let viewing = Viewer::<S>::bindings().run(side).expect("bindings");
        viewer.join(viewing.kinds(), up);
        viewer
    }
    of(side, connection)
}

#[tokio::test(start_paused = true)]
async fn a_picture_that_never_ends_is_given_up() {
    let latest = within(ending(|| Endless)).await;
    assert_eq!(latest.image, None);
}

#[tokio::test(start_paused = true)]
async fn a_tile_of_another_picture_is_refused() {
    let outside = || {
        let tile = remote::Tile {
            x: 2,
            y: 0,
            data: tile(),
        };
        stock::list([tile.into()], picture::Drawing::Drawn)
    };
    assert_eq!(within(ending(outside)).await.image, None);
}
