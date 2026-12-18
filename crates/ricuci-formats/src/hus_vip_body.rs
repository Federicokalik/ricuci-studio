// SPDX-License-Identifier: AGPL-3.0-or-later
// Ported from the Ricuci converter v0.4.0, packages/core/src/writers/hus-vip-
// body.ts (MIT, same author), in turn a port of pyembroidery the HUS/VIP
// command conventions (MIT, see NOTICE).

//! Shared body of the HUS and VIP writers.

use crate::{
    Command, MachineDesign, Thread, UnsupportedReason, Warning, WriteError,
    binary::{pyround, to_int32},
    embcompress, encoder, settings, transforms,
};

pub(crate) struct Body {
    pub threads: Vec<Thread>,
    pub warnings: Vec<Warning>,
    pub count: usize,
    pub extents: [i64; 4],
    pub commands: Vec<u8>,
    pub xs: Vec<u8>,
    pub ys: Vec<u8>,
}

pub(crate) fn build(design: &MachineDesign) -> Result<Body, WriteError> {
    let mut normalized = encoder::normalize(design, &settings::HUS)?;
    transforms::interpolate_stop_as_duplicate_color(
        &mut normalized.records,
        &mut normalized.threads,
    );
    let mut commands = Vec::new();
    let mut xs = Vec::new();
    let mut ys = Vec::new();
    let (mut px, mut py) = (0.0, 0.0);
    for r in &normalized.records {
        let cmd = match r.command {
            Command::Stitch => 0x80,
            Command::Jump => 0x81,
            Command::ColorChange => 0x84,
            Command::Trim => 0x88,
            Command::End => break,
            Command::Stop => continue,
        };
        let dx = pyround(r.x - px);
        let dy = pyround(r.y - py);
        px += dx;
        py += dy;
        commands.push(cmd);
        xs.push(to_int32(dx) as u8);
        ys.push(to_int32(-dy) as u8);
    }
    commands.push(0x90);
    xs.push(0);
    ys.push(0);
    if commands.len() > u16::MAX as usize {
        return Err(WriteError::Unsupported(UnsupportedReason::TooManyRecords));
    }
    let extents = MachineDesign {
        records: normalized.records,
        ..MachineDesign::default()
    }
    .extents();
    let extents = [
        pyround(extents.max_x) as i64,
        pyround(-extents.min_y) as i64,
        pyround(extents.min_x) as i64,
        pyround(-extents.max_y) as i64,
    ];
    let count = commands.len();
    let compress = |bytes: &[u8]| {
        embcompress::compress(bytes)
            .map_err(|_| WriteError::Unsupported(UnsupportedReason::TooManyRecords))
    };
    Ok(Body {
        threads: normalized.threads,
        warnings: normalized.warnings,
        count,
        extents,
        commands: compress(&commands)?,
        xs: compress(&xs)?,
        ys: compress(&ys)?,
    })
}
