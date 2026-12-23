// SPDX-License-Identifier: AGPL-3.0-or-later

//! The types of the batch conversion in bytes.

use ricuci_formats::batch::{FileReport, Note, Options, Outcome, Output, Target};
use ricuci_formats::{Format, Hoop, ReadError, UnsupportedReason, WarningCode, WriteError};

use crate::wire::{wire_enum, wire_struct};

wire_enum!(Target {
    0 => Machine { name, format, hoops },
    1 => Format(format),
});
wire_struct!(Options {
    check,
    fit,
    owned_threads,
    label,
});
wire_struct!(Hoop {
    width,
    height,
    name,
});
wire_enum!(Format {
    0 => Dst,
    1 => Exp,
    2 => Hus,
    3 => Jef,
    4 => Pcs,
    5 => Pec,
    6 => Pes,
    7 => Sew,
    8 => Shv,
    9 => Vip,
    10 => Vp3,
    11 => Xxx,
    12 => Zhs,
});

wire_struct!(FileReport {
    name,
    from,
    size,
    stitches,
    outcome,
    notes,
    outputs,
});
wire_enum!(Outcome {
    0 => Done,
    1 => Changed,
    2 => PartlySkipped,
    3 => Unreadable,
    4 => NeedsSplit,
});
wire_struct!(Output {
    target,
    format,
    hoop,
    scale_percent,
    bytes,
});
wire_enum!(open Note {
    0 => Read(error),
    1 => Scaled { target, percent },
    2 => ColorsReplaced { target, count },
    3 => FitsTurned { target },
    4 => TooLarge { target },
    5 => NoColors { target },
    6 => Warning { target, code },
    7 => Write { target, error },
    8 => OwnedSkipped { owned },
});
wire_enum!(open ReadError {
    0 => NotReadable(format),
    1 => BadSignature,
    2 => Truncated,
    3 => Corrupt { what },
    4 => TooLarge,
});
wire_enum!(open WriteError {
    0 => NotWritable(format),
    1 => Unsupported(reason),
    2 => InvalidOption { name },
    3 => NonFinite,
});
wire_enum!(open UnsupportedReason {
    0 => Empty,
    1 => MultiColor,
    2 => Trim,
    3 => Jump,
    4 => Stop,
    5 => DeltaRange,
    6 => TooManyRecords,
    7 => TooLarge,
});
wire_enum!(open WarningCode {
    0 => Delta63Shifted,
    1 => Metadata0x83Zeroed,
    2 => FillerThread,
    3 => ColorQuantized,
    4 => HoopFitExceeded,
    5 => HoopUnsupported,
    6 => TrimDropped,
});
