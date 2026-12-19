// SPDX-License-Identifier: AGPL-3.0-or-later

//! Icons the mockup does not have, drawn in the same style: stroke 1.6 on the
//! 24 grid, rounded corners and joins (ADR 0015, point 3).

use crate::icons::data::{Icon, IconPart};

/// Annulla.
pub const UNDO: Icon = Icon {
    name: "undo",
    view: [24.0, 24.0],
    dash: None,
    fill: false,
    parts: &[IconPart::Path("M8 5L3 10l5 5M3 10h11a6 6 0 0 1 0 12h-3")],
};

/// Ripeti.
pub const REDO: Icon = Icon {
    name: "redo",
    view: [24.0, 24.0],
    dash: None,
    fill: false,
    parts: &[IconPart::Path("M16 5l5 5-5 5M21 10H10a6 6 0 0 0 0 12h3")],
};

/// Apri.
pub const OPEN: Icon = Icon {
    name: "open",
    view: [24.0, 24.0],
    dash: None,
    fill: false,
    parts: &[IconPart::Path("M3 7h6l2 2h10v10H3z")],
};

/// Salva.
pub const SAVE: Icon = Icon {
    name: "save",
    view: [24.0, 24.0],
    dash: None,
    fill: false,
    parts: &[IconPart::Path("M5 4h11l3 3v13H5zM8 4v5h7V4M8 20v-6h8v6")],
};

/// Esporta.
pub const EXPORT: Icon = Icon {
    name: "export",
    view: [24.0, 24.0],
    dash: None,
    fill: false,
    parts: &[IconPart::Path("M12 3v12M8 7l4-4 4 4M5 14v5h14v-5")],
};

/// Elimina.
pub const DELETE: Icon = Icon {
    name: "delete",
    view: [24.0, 24.0],
    dash: None,
    fill: false,
    parts: &[IconPart::Path(
        "M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13M10 11v6M14 11v6",
    )],
};

/// Duplica.
pub const DUPLICATE: Icon = Icon {
    name: "duplicate",
    view: [24.0, 24.0],
    dash: None,
    fill: false,
    parts: &[IconPart::Path("M9 9h11v11H9zM5 15H4V4h11v1")],
};

/// Specchia orizzontalmente.
pub const MIRROR_HORIZONTAL: Icon = Icon {
    name: "mirror_horizontal",
    view: [24.0, 24.0],
    dash: None,
    fill: false,
    parts: &[IconPart::Path("M12 3v18M8 7L4 12l4 5zM16 7l4 5-4 5z")],
};

/// Specchia verticalmente.
pub const MIRROR_VERTICAL: Icon = Icon {
    name: "mirror_vertical",
    view: [24.0, 24.0],
    dash: None,
    fill: false,
    parts: &[IconPart::Path("M3 12h18M7 8l5-4 5 4zM7 16l5 4 5-4z")],
};

/// Ruota di 90°.
pub const ROTATE: Icon = Icon {
    name: "rotate",
    view: [24.0, 24.0],
    dash: None,
    fill: false,
    parts: &[IconPart::Path("M20 12a8 8 0 1 1-2.3-5.6M20 4v5h-5")],
};

/// Adatta alla finestra.
pub const FIT: Icon = Icon {
    name: "fit",
    view: [24.0, 24.0],
    dash: None,
    fill: false,
    parts: &[IconPart::Path("M4 9V4h5M15 4h5v5M20 15v5h-5M9 20H4v-5")],
};

/// Ingrandisci.
pub const ZOOM_IN: Icon = Icon {
    name: "zoom_in",
    view: [24.0, 24.0],
    dash: None,
    fill: false,
    parts: &[
        IconPart::Circle {
            cx: 11.0,
            cy: 11.0,
            r: 6.5,
        },
        IconPart::Path("M16 16l4.5 4.5M8 11h6M11 8v6"),
    ],
};

/// Riduci.
pub const ZOOM_OUT: Icon = Icon {
    name: "zoom_out",
    view: [24.0, 24.0],
    dash: None,
    fill: false,
    parts: &[
        IconPart::Circle {
            cx: 11.0,
            cy: 11.0,
            r: 6.5,
        },
        IconPart::Path("M16 16l4.5 4.5M8 11h6"),
    ],
};

/// Chiudi.
pub const CLOSE: Icon = Icon {
    name: "close",
    view: [24.0, 24.0],
    dash: None,
    fill: false,
    parts: &[IconPart::Path("M6 6l12 12M18 6L6 18")],
};

/// Rettangolo, tipo di forma.
pub const SHAPE_RECTANGLE: Icon = Icon {
    name: "shape_rectangle",
    view: [24.0, 24.0],
    dash: None,
    fill: false,
    parts: &[IconPart::Path("M4 6h16v12H4z")],
};

/// Ellisse, tipo di forma.
pub const SHAPE_ELLIPSE: Icon = Icon {
    name: "shape_ellipse",
    view: [24.0, 24.0],
    dash: None,
    fill: false,
    parts: &[IconPart::Path("M12 6a6 6 0 1 0 0 12a6 6 0 1 0 0-12z")],
};

/// Poligono, tipo di forma.
pub const SHAPE_POLYGON: Icon = Icon {
    name: "shape_polygon",
    view: [24.0, 24.0],
    dash: None,
    fill: false,
    parts: &[IconPart::Path("M12 4l7 4v8l-7 4-7-4V8z")],
};

/// Cuore, tipo di forma (P6).
pub const SHAPE_HEART: Icon = Icon {
    name: "shape_heart",
    view: [24.0, 24.0],
    dash: None,
    fill: false,
    parts: &[IconPart::Path(
        "M12 19C8 16.5 5 13.5 5 10a3.5 3.5 0 0 1 7-1.5a3.5 3.5 0 0 1 7 1.5c0 3.5-3 6.5-7 9z",
    )],
};

/// Stella, tipo di forma (P6).
pub const SHAPE_STAR: Icon = Icon {
    name: "shape_star",
    view: [24.0, 24.0],
    dash: None,
    fill: false,
    parts: &[IconPart::Path(
        "M12 4l2.4 5.2 5.6.6-4.2 3.8 1.2 5.6L12 16.4l-5 2.8 1.2-5.6L4 9.8l5.6-.6z",
    )],
};

/// Anello, tipo di forma (P6).
pub const SHAPE_RING: Icon = Icon {
    name: "shape_ring",
    view: [24.0, 24.0],
    dash: None,
    fill: false,
    parts: &[IconPart::Path(
        "M12 5a7 7 0 1 0 0 14a7 7 0 1 0 0-14zM12 9a3 3 0 1 0 0 6a3 3 0 1 0 0-6z",
    )],
};

/// Curve morbide.
pub const SMOOTH_CURVE: Icon = Icon {
    name: "smooth_curve",
    view: [24.0, 24.0],
    dash: None,
    fill: false,
    parts: &[IconPart::Path("M3 14c3-6 6-6 9 0s6 6 9 0")],
};

/// Every extra icon, in the order of this file.
pub const ALL: &[Icon] = &[
    UNDO,
    REDO,
    OPEN,
    SAVE,
    EXPORT,
    DELETE,
    DUPLICATE,
    MIRROR_HORIZONTAL,
    MIRROR_VERTICAL,
    ROTATE,
    FIT,
    ZOOM_IN,
    ZOOM_OUT,
    CLOSE,
    SHAPE_RECTANGLE,
    SHAPE_ELLIPSE,
    SHAPE_POLYGON,
    SHAPE_HEART,
    SHAPE_STAR,
    SHAPE_RING,
    SMOOTH_CURVE,
];
