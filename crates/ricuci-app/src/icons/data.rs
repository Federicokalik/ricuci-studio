// SPDX-License-Identifier: AGPL-3.0-or-later

//! The icons of the mockup (`docs/ui/mockup/Main.dc.html`), as data.
//!
//! Each [`Icon`] is the drawing of one `<svg>` of the mockup: its viewBox and
//! its elements, copied as they are (paths verbatim). Stroke icons use the
//! text colour and a 1.6 pt stroke on the 24 grid; `dash` is the
//! `stroke-dasharray` of the mockup.

/// One element of an icon.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum IconPart {
    /// An SVG path, verbatim (`d` attribute).
    Path(&'static str),
    /// A rectangle (`<rect>`), with the corner radius `rx` (0 without).
    Rect {
        /// Left.
        x: f32,
        /// Top.
        y: f32,
        /// Width.
        w: f32,
        /// Height.
        h: f32,
        /// Corner radius.
        rx: f32,
    },
    /// A circle (`<circle>`).
    Circle {
        /// Centre x.
        cx: f32,
        /// Centre y.
        cy: f32,
        /// Radius.
        r: f32,
    },
}

/// One icon of the mockup.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Icon {
    /// Name, snake case in English (`tool_select`, `theme_dark`, …).
    pub name: &'static str,
    /// Width and height of the viewBox.
    pub view: [f32; 2],
    /// `stroke-dasharray`, if the mockup gives one.
    pub dash: Option<[f32; 2]>,
    /// The shape is filled rather than stroked.
    pub fill: bool,
    /// The elements, in the order of the mockup.
    pub parts: &'static [IconPart],
}

/// Seleziona (V).
pub const TOOL_SELECT: Icon = Icon {
    name: "tool_select",
    view: [24.0, 24.0],
    dash: None,
    fill: false,
    parts: &[IconPart::Path("M5 3.5l13.5 7-5.8 1.9-2.2 6.1z")],
};

/// Sposta (H).
pub const TOOL_PAN: Icon = Icon {
    name: "tool_pan",
    view: [24.0, 24.0],
    dash: None,
    fill: false,
    parts: &[IconPart::Path(
        "M12 3v18M3 12h18M9 6l3-3 3 3M9 18l3 3 3-3M6 9l-3 3 3 3M18 9l3 3-3 3",
    )],
};

/// Punti ago (K).
pub const TOOL_POINTS: Icon = Icon {
    name: "tool_points",
    view: [24.0, 24.0],
    dash: None,
    fill: false,
    parts: &[IconPart::Path(
        "M4 19L8 6l4 13 4-13 3 9M4 19h.01M8 6h.01M12 19h.01M16 6h.01",
    )],
};

/// Nodi (A).
pub const TOOL_NODES: Icon = Icon {
    name: "tool_nodes",
    view: [24.0, 24.0],
    dash: None,
    fill: false,
    parts: &[IconPart::Path(
        "M4 19C7 8 17 8 20 19M2 17h4v4H2zM18 17h4v4h-4zM10 8h4v4h-4z",
    )],
};

/// Linea (R).
pub const TOOL_LINE: Icon = Icon {
    name: "tool_line",
    view: [24.0, 24.0],
    dash: Some([3.5, 3.0]),
    fill: false,
    parts: &[IconPart::Path("M4 20C8 12 14 14 20 4")],
};

/// Colonna (S).
pub const TOOL_COLUMN: Icon = Icon {
    name: "tool_column",
    view: [24.0, 24.0],
    dash: None,
    fill: false,
    parts: &[IconPart::Path(
        "M7 4l10 2.5L7 9l10 2.5L7 14l10 2.5L7 19l10 1.5",
    )],
};

/// Riempi (F).
pub const TOOL_FILL: Icon = Icon {
    name: "tool_fill",
    view: [24.0, 24.0],
    dash: None,
    fill: false,
    parts: &[IconPart::Path(
        "M4 6h7M13 6h7M4 10h3M9 10h8M19 10h1M4 14h6M12 14h8M4 18h3M9 18h8M19 18h1",
    )],
};

/// Forme (U).
pub const TOOL_SHAPES: Icon = Icon {
    name: "tool_shapes",
    view: [24.0, 24.0],
    dash: None,
    fill: false,
    parts: &[IconPart::Path(
        "M14.5 9a5.5 5.5 0 1 0-5.5 5.5M10 10h10v10H10z",
    )],
};

/// Misura (M).
pub const TOOL_MEASURE: Icon = Icon {
    name: "tool_measure",
    view: [24.0, 24.0],
    dash: None,
    fill: false,
    parts: &[IconPart::Path(
        "M3 16.5L16.5 3 21 7.5 7.5 21zM7 12.5l2 2M10 9.5l1.5 1.5M13 6.5l2 2",
    )],
};

/// Testo.
pub const LINK_TEXT: Icon = Icon {
    name: "link_text",
    view: [24.0, 24.0],
    dash: None,
    fill: false,
    parts: &[IconPart::Path("M5 7V5h14v2M12 5v14M9 19h6")],
};

/// Da foto.
pub const LINK_PHOTO: Icon = Icon {
    name: "link_photo",
    view: [24.0, 24.0],
    dash: None,
    fill: false,
    parts: &[IconPart::Path(
        "M3 7h4l2-2.5h6L17 7h4v12H3zM12 10a3.2 3.2 0 1 0 0 6.4 3.2 3.2 0 0 0 0-6.4z",
    )],
};

/// Appliqué.
pub const LINK_APPLIQUE: Icon = Icon {
    name: "link_applique",
    view: [24.0, 24.0],
    dash: None,
    fill: false,
    parts: &[IconPart::Path(
        "M3.5 3.5h17v17h-17zM8 15l3-5 2.5 3.5L15 12l2 3H8z",
    )],
};

/// Più telai.
pub const LINK_MULTI_HOOP: Icon = Icon {
    name: "link_multi_hoop",
    view: [24.0, 24.0],
    dash: None,
    fill: false,
    parts: &[IconPart::Path(
        "M4 4h7v7H4zM13 4h7v7h-7zM4 13h7v7H4zM13 13h7v7h-7z",
    )],
};

/// Sole, icona per passare al tema chiaro.
pub const THEME_LIGHT: Icon = Icon {
    name: "theme_light",
    view: [24.0, 24.0],
    dash: None,
    fill: false,
    parts: &[IconPart::Path(
        "M12 4V2M12 22v-2M4 12H2M22 12h-2M5.6 5.6L4.2 4.2M19.8 19.8l-1.4-1.4M5.6 18.4l-1.4 1.4M19.8 4.2l-1.4 1.4M12 7.5a4.5 4.5 0 1 0 0 9 4.5 4.5 0 0 0 0-9z",
    )],
};

/// Luna, icona per passare al tema scuro.
pub const THEME_DARK: Icon = Icon {
    name: "theme_dark",
    view: [24.0, 24.0],
    dash: None,
    fill: false,
    parts: &[IconPart::Path(
        "M20 14.5A8 8 0 1 1 9.5 4a6.5 6.5 0 0 0 10.5 10.5z",
    )],
};

/// Pausa.
pub const PAUSE: Icon = Icon {
    name: "pause",
    view: [24.0, 24.0],
    dash: None,
    fill: true,
    parts: &[IconPart::Path("M6 5h4v14H6zM14 5h4v14h-4z")],
};

/// Riproduci la cucitura.
pub const PLAY: Icon = Icon {
    name: "play",
    view: [24.0, 24.0],
    dash: None,
    fill: true,
    parts: &[IconPart::Path("M7 4.5v15l13-7.5z")],
};

/// Corsa.
pub const STITCH_RUNNING: Icon = Icon {
    name: "stitch_running",
    view: [56.0, 30.0],
    dash: Some([5.0, 3.0]),
    fill: false,
    parts: &[IconPart::Path("M3 22C14 6 28 26 53 8")],
};

/// Satin.
pub const STITCH_SATIN: Icon = Icon {
    name: "stitch_satin",
    view: [56.0, 30.0],
    dash: None,
    fill: false,
    parts: &[IconPart::Path(
        "M6 6L12 24M10 5L16 25M14 5L20 25M18 5L24 25M22 5L28 25M26 5L32 25M30 5L36 25M34 5L40 25M38 5L44 25M42 5L48 25",
    )],
};

/// Riempimento.
pub const STITCH_FILL: Icon = Icon {
    name: "stitch_fill",
    view: [56.0, 30.0],
    dash: None,
    fill: false,
    parts: &[IconPart::Path(
        "M4 6h12M19 6h12M34 6h12M4 12h5M12 12h12M27 12h12M42 12h10M4 18h12M19 18h12M34 18h12M4 24h5M12 24h12M27 24h12M42 24h10",
    )],
};

/// Nuovo progetto.
pub const NEW_PROJECT: Icon = Icon {
    name: "new_project",
    view: [24.0, 24.0],
    dash: None,
    fill: false,
    parts: &[IconPart::Path("M12 5v14M5 12h14")],
};

/// Pannelli agganciati.
pub const PANELS_DOCKED: Icon = Icon {
    name: "panels_docked",
    view: [24.0, 24.0],
    dash: None,
    fill: false,
    parts: &[
        IconPart::Rect {
            x: 3.0,
            y: 4.0,
            w: 18.0,
            h: 16.0,
            rx: 1.5,
        },
        IconPart::Path("M8 4v16M16 4v16M8 15h8"),
    ],
};

/// Pannelli flottanti.
pub const PANELS_FLOATING: Icon = Icon {
    name: "panels_floating",
    view: [24.0, 24.0],
    dash: None,
    fill: false,
    parts: &[
        IconPart::Rect {
            x: 3.0,
            y: 4.0,
            w: 18.0,
            h: 16.0,
            rx: 1.5,
        },
        IconPart::Rect {
            x: 5.5,
            y: 7.0,
            w: 3.0,
            h: 9.0,
            rx: 1.0,
        },
        IconPart::Rect {
            x: 14.0,
            y: 7.0,
            w: 4.5,
            h: 10.5,
            rx: 1.0,
        },
    ],
};

/// Lente, apre Comandi (⌘K).
pub const SEARCH: Icon = Icon {
    name: "search",
    view: [24.0, 24.0],
    dash: None,
    fill: false,
    parts: &[
        IconPart::Circle {
            cx: 11.0,
            cy: 11.0,
            r: 6.5,
        },
        IconPart::Path("M16 16l4.5 4.5"),
    ],
};

/// Freccia, pulsante Invia.
pub const GO: Icon = Icon {
    name: "go",
    view: [24.0, 24.0],
    dash: None,
    fill: false,
    parts: &[IconPart::Path("M5 12h13M13 6l6 6-6 6")],
};

/// Colore precedente.
pub const PREV_COLOR: Icon = Icon {
    name: "prev_color",
    view: [24.0, 24.0],
    dash: None,
    fill: true,
    parts: &[IconPart::Path("M6 5v14M18 6l-8 6 8 6z")],
};

/// Colore successivo.
pub const NEXT_COLOR: Icon = Icon {
    name: "next_color",
    view: [24.0, 24.0],
    dash: None,
    fill: true,
    parts: &[IconPart::Path("M18 5v14M6 6l8 6-8 6z")],
};

/// Stella a quattro punte (IA).
pub const AI: Icon = Icon {
    name: "ai",
    view: [24.0, 24.0],
    dash: None,
    fill: true,
    parts: &[IconPart::Path(
        "M12 3l2.2 5.8L20 11l-5.8 2.2L12 19l-2.2-5.8L4 11l5.8-2.2z",
    )],
};

/// Sposta prima nella sequenza.
pub const MOVE_UP: Icon = Icon {
    name: "move_up",
    view: [24.0, 24.0],
    dash: None,
    fill: false,
    parts: &[IconPart::Path("M6 15l6-6 6 6")],
};

/// Sposta dopo nella sequenza.
pub const MOVE_DOWN: Icon = Icon {
    name: "move_down",
    view: [24.0, 24.0],
    dash: None,
    fill: false,
    parts: &[IconPart::Path("M6 9l6 6 6-6")],
};

/// Maniglia di trascinamento della sequenza.
pub const DRAG_HANDLE: Icon = Icon {
    name: "drag_handle",
    view: [12.0, 14.0],
    dash: None,
    fill: true,
    parts: &[
        IconPart::Circle {
            cx: 3.5,
            cy: 3.0,
            r: 1.3,
        },
        IconPart::Circle {
            cx: 8.5,
            cy: 3.0,
            r: 1.3,
        },
        IconPart::Circle {
            cx: 3.5,
            cy: 7.0,
            r: 1.3,
        },
        IconPart::Circle {
            cx: 8.5,
            cy: 7.0,
            r: 1.3,
        },
        IconPart::Circle {
            cx: 3.5,
            cy: 11.0,
            r: 1.3,
        },
        IconPart::Circle {
            cx: 8.5,
            cy: 11.0,
            r: 1.3,
        },
    ],
};

/// Every icon, in the order of this file.
pub const ALL: &[Icon] = &[
    TOOL_SELECT,
    TOOL_PAN,
    TOOL_POINTS,
    TOOL_NODES,
    TOOL_LINE,
    TOOL_COLUMN,
    TOOL_FILL,
    TOOL_SHAPES,
    TOOL_MEASURE,
    LINK_TEXT,
    LINK_PHOTO,
    LINK_APPLIQUE,
    LINK_MULTI_HOOP,
    THEME_LIGHT,
    THEME_DARK,
    PAUSE,
    PLAY,
    STITCH_RUNNING,
    STITCH_SATIN,
    STITCH_FILL,
    NEW_PROJECT,
    PANELS_DOCKED,
    PANELS_FLOATING,
    SEARCH,
    GO,
    PREV_COLOR,
    NEXT_COLOR,
    AI,
    MOVE_UP,
    MOVE_DOWN,
    DRAG_HANDLE,
];
