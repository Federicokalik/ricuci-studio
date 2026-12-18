// SPDX-License-Identifier: AGPL-3.0-or-later

//! The mesh of a real design is deterministic (DoD generale: test di hash).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;

use ricuci_app::mesh;
use ricuci_formats::Format;

#[test]
fn the_mesh_of_the_unicorn_is_stable() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../ricuci-formats/tests/corpus/ts/unicorn-6x10.jef");
    let design = ricuci_formats::read(Format::Jef, &std::fs::read(path).unwrap()).unwrap();
    let mesh = mesh::build(&design);
    assert_eq!(mesh.stats.stitches, 38_967);
    assert_eq!(mesh.stats.colors, 6);
    assert_eq!(mesh.stats.jumps, 305);
    assert_eq!(mesh.stats.trims, 35);
    assert_eq!(mesh.instances.len(), 39_225);
    assert_eq!(mesh::fnv1a(&mesh.bytes()), HASH, "update only on purpose");
}

/// Hash of the mesh of `unicorn-6x10.jef`.
const HASH: u64 = 0xbf8b_f0fd_9526_e89c;
