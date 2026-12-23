// SPDX-License-Identifier: AGPL-3.0-or-later

//! The actions of the application: one registry for the header, the shortcuts
//! and the command palette (ADR 0015, point 8).
//!
//! Every [`Action`] has a translated label, an optional shortcut and, when it
//! is off, the reason why ([`Disabled`], with its catalogue key). Selection
//! actions create `ricuci-doc` commands and run them through the history of
//! the editor.

use eframe::egui;
use ricuci_doc::auto::{self, Refusal};
use ricuci_doc::{Command, CommandKind, Document, MirrorAxis, Object, ObjectId, TransformOp, Vec2};

use crate::RicuciApp;
use crate::camera::ZOOM_STEP;
use crate::editor::{Mode, PanelStyle, Tool};
use crate::i18n::tr;
use crate::panels::layout::{tool_key, tool_name};
use crate::view::ViewMode;

/// Why Unisci or Sottrai refused the selection, in a copyable form.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RefusalKind {
    /// Unisci: fewer than two objects selected.
    WrongCount,
    /// Sottrai: not exactly two objects selected.
    ExactlyTwo,
    /// An object is not a fill shape.
    NotAFill,
    /// A shape is open.
    Open,
    /// An object already has contours or knockouts.
    HasContours,
    /// The shapes do not overlap.
    NoOverlap,
    /// The geometry refused the operation.
    Geometry,
}

impl RefusalKind {
    /// Copies the kind of `refusal`.
    #[must_use]
    pub const fn of(refusal: &Refusal) -> Self {
        match refusal {
            Refusal::WrongCount => Self::WrongCount,
            Refusal::NotAFill(_) => Self::NotAFill,
            Refusal::Open(_) => Self::Open,
            Refusal::HasContours(_) => Self::HasContours,
            Refusal::NoOverlap => Self::NoOverlap,
            Refusal::Geometry(_) => Self::Geometry,
            _ => Self::Geometry,
        }
    }

    /// Catalogue key of the reason.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::WrongCount => "command.reason_refusal_count",
            Self::ExactlyTwo => "command.reason_refusal_exactly_two",
            Self::NotAFill => "command.reason_refusal_not_fill",
            Self::Open => "command.reason_refusal_open",
            Self::HasContours => "command.reason_refusal_has_contours",
            Self::NoOverlap => "command.reason_refusal_no_overlap",
            Self::Geometry => "command.reason_refusal_geometry",
        }
    }

    /// Translated text of the reason.
    #[must_use]
    pub fn text(self) -> &'static str {
        match self {
            Self::WrongCount => tr("command.reason_refusal_count"),
            Self::ExactlyTwo => tr("command.reason_refusal_exactly_two"),
            Self::NotAFill => tr("command.reason_refusal_not_fill"),
            Self::Open => tr("command.reason_refusal_open"),
            Self::HasContours => tr("command.reason_refusal_has_contours"),
            Self::NoOverlap => tr("command.reason_refusal_no_overlap"),
            Self::Geometry => tr("command.reason_refusal_geometry"),
        }
    }
}

/// Why an action is off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Disabled {
    /// Nothing to undo.
    NothingToUndo,
    /// Nothing to redo.
    NothingToRedo,
    /// The action needs a selected object.
    NoSelection,
    /// The clipboard is empty.
    EmptyClipboard,
    /// The document has no objects.
    EmptyDesign,
    /// The tool or action needs the Expert mode.
    ExpertOnly,
    /// Unisci or Sottrai refused the selection.
    Refusal(RefusalKind),
}

impl Disabled {
    /// Catalogue key of the reason.
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Self::NothingToUndo => "command.reason_nothing_to_undo",
            Self::NothingToRedo => "command.reason_nothing_to_redo",
            Self::NoSelection => "command.reason_no_selection",
            Self::EmptyClipboard => "command.reason_empty_clipboard",
            Self::EmptyDesign => "command.reason_empty_design",
            Self::ExpertOnly => "command.reason_expert_only",
            Self::Refusal(kind) => kind.key(),
        }
    }

    /// Translated text of the reason.
    #[must_use]
    pub fn text(self) -> &'static str {
        match self {
            Self::NothingToUndo => tr("command.reason_nothing_to_undo"),
            Self::NothingToRedo => tr("command.reason_nothing_to_redo"),
            Self::NoSelection => tr("command.reason_no_selection"),
            Self::EmptyClipboard => tr("command.reason_empty_clipboard"),
            Self::EmptyDesign => tr("command.reason_empty_design"),
            Self::ExpertOnly => tr("command.reason_expert_only"),
            Self::Refusal(kind) => kind.text(),
        }
    }
}

/// The command of Unisci on the selection `ids` of `doc`, or why it is off.
///
/// # Errors
///
/// The [`Disabled`] reason of the refusal.
pub fn merge_from_selection(doc: &Document, ids: &[ObjectId]) -> Result<Command, Disabled> {
    auto::merge_command(doc, ids).map_err(|r| Disabled::Refusal(RefusalKind::of(&r)))
}

/// The command of Sottrai on the selection `ids` of `doc` (the shape that
/// sews later, above, becomes the hole of the one below), or why it is off.
///
/// # Errors
///
/// The [`Disabled`] reason of the refusal.
pub fn subtract_from_selection(doc: &Document, ids: &[ObjectId]) -> Result<Command, Disabled> {
    let [a, b] = ids else {
        return Err(Disabled::Refusal(RefusalKind::ExactlyTwo));
    };
    let command = match (doc.index_of(*a), doc.index_of(*b)) {
        (Some(ia), Some(ib)) if ia > ib => auto::subtract_command(doc, *a, *b),
        (Some(_), Some(_)) => auto::subtract_command(doc, *b, *a),
        _ => auto::subtract_command(doc, *a, *b),
    };
    command.map_err(|r| Disabled::Refusal(RefusalKind::of(&r)))
}

/// One command of the application.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Action {
    /// New empty document.
    New,
    /// Open a `.ric` or machine file.
    Open,
    /// Save the `.ric` file.
    Save,
    /// Save the `.ric` file under a new name.
    SaveAs,
    /// Open the export menu of the ten machine formats.
    Export,
    /// Undo the last step.
    Undo,
    /// Redo the last undone step.
    Redo,
    /// Delete the selected objects.
    Delete,
    /// Duplicate the selected objects.
    Duplicate,
    /// Copy the selected objects to the internal clipboard.
    Copy,
    /// Paste the clipboard.
    Paste,
    /// Select every object.
    SelectAll,
    /// Clear the selection.
    Deselect,
    /// Mirror the selection horizontally.
    MirrorHorizontal,
    /// Mirror the selection vertically.
    MirrorVertical,
    /// Rotate the selection by 90°.
    Rotate90,
    /// Join the selected fills into one (Expert).
    Merge,
    /// Cut the upper selected fill out of the lower one (Expert).
    Subtract,
    /// Show a view of the stitches.
    View(ViewMode),
    /// Switch between Simple and Expert.
    ToggleMode,
    /// Switch between light and dark theme.
    ToggleTheme,
    /// Switch between docked and floating panels.
    TogglePanels,
    /// Open the command palette.
    Commands,
    /// Frame the hoop.
    Fit,
    /// Zoom in by one step.
    ZoomIn,
    /// Zoom out by one step.
    ZoomOut,
    /// Open the sewing check: the Controllo tab in Expert, the card in Simple.
    OpenCheck,
    /// Turn the density map on or off.
    ToggleDensity,
    /// Choose a tool.
    Tool(Tool),
    /// Open the Lettering and monograms page (P7).
    OpenLettering,
    /// Open the Guided appliqué page (P7).
    OpenApplique,
    /// Open the window of the font libraries (ADR 0021).
    MoreFonts,
    /// Open the Divide on more hoops page (P8, ADR 0022).
    OpenMultiHoop,
    /// Open the Simulate and work sheet page (P8).
    OpenProduction,
    /// Open the Send to the machine page (P8, ADR 0023).
    OpenSend,
    /// Open the Production queue page (P8, ADR 0023).
    OpenQueue,
    /// Open the Placement print page (P8, ADR 0024).
    OpenPrint,
    /// Open the Home (P9, ADR 0025).
    OpenHome,
    /// Open the Library of threads and designs (P9, ADR 0026).
    OpenLibrary,
    /// Open the Batch conversion page (P9, ADR 0027).
    OpenConvert,
    /// Open the Version history (P9, ADR 0028).
    OpenHistory,
    /// Open the Settings (P9, ADR 0025).
    OpenSettings,
}

impl Action {
    /// Every action, in the order of the command palette.
    #[must_use]
    pub fn all() -> Vec<Self> {
        let mut actions = vec![
            Self::New,
            Self::Open,
            Self::Save,
            Self::SaveAs,
            Self::Export,
            Self::Undo,
            Self::Redo,
            Self::Delete,
            Self::Duplicate,
            Self::Copy,
            Self::Paste,
            Self::SelectAll,
            Self::Deselect,
            Self::MirrorHorizontal,
            Self::MirrorVertical,
            Self::Rotate90,
            Self::Merge,
            Self::Subtract,
        ];
        actions.extend(ViewMode::ALL.into_iter().map(Self::View));
        actions.extend([
            Self::ToggleMode,
            Self::ToggleTheme,
            Self::TogglePanels,
            Self::Commands,
            Self::OpenCheck,
            Self::ToggleDensity,
            Self::Fit,
            Self::ZoomIn,
            Self::ZoomOut,
        ]);
        actions.extend(Tool::ALL.into_iter().map(Self::Tool));
        actions.extend([Self::OpenLettering, Self::OpenApplique, Self::MoreFonts]);
        actions.extend([
            Self::OpenMultiHoop,
            Self::OpenProduction,
            Self::OpenSend,
            Self::OpenQueue,
            Self::OpenPrint,
        ]);
        actions.extend([
            Self::OpenHome,
            Self::OpenLibrary,
            Self::OpenConvert,
            Self::OpenHistory,
            Self::OpenSettings,
        ]);
        actions
    }

    /// Catalogue key of the label.
    #[must_use]
    pub fn label_key(self, app: &RicuciApp) -> &'static str {
        match self {
            Self::New => "command.new",
            Self::Open => "command.open",
            Self::Save => "command.save",
            Self::SaveAs => "command.save_as",
            Self::Export => "command.export",
            Self::Undo => "command.undo",
            Self::Redo => "command.redo",
            Self::Delete => "command.delete",
            Self::Duplicate => "command.duplicate",
            Self::Copy => "command.copy",
            Self::Paste => "command.paste",
            Self::SelectAll => "command.select_all",
            Self::Deselect => "command.deselect",
            Self::MirrorHorizontal => "command.mirror_horizontal",
            Self::MirrorVertical => "command.mirror_vertical",
            Self::Rotate90 => "command.rotate_90",
            Self::Merge => "command.merge",
            Self::Subtract => "command.subtract",
            Self::View(ViewMode::Realistic) => "command.view_realistic",
            Self::View(ViewMode::Stitches) => "command.view_stitches",
            Self::View(ViewMode::Outlines) => "command.view_outlines",
            Self::ToggleMode => match app.editor.mode {
                Mode::Simple => "command.pass_expert",
                Mode::Expert => "command.pass_simple",
            },
            Self::ToggleTheme => {
                if ui_theme_is_dark(app) {
                    "command.theme_light"
                } else {
                    "command.theme_dark"
                }
            }
            Self::TogglePanels => match app.editor.panels {
                PanelStyle::Docked => "command.panels_floating",
                PanelStyle::Floating => "command.panels_docked",
            },
            Self::Commands => "command.commands",
            Self::OpenCheck => "command.open_check",
            Self::ToggleDensity => "command.toggle_density",
            Self::Fit => "command.fit",
            Self::ZoomIn => "command.zoom_in",
            Self::ZoomOut => "command.zoom_out",
            Self::Tool(tool) => match tool {
                Tool::Select => "tool.select",
                Tool::Pan => "tool.pan",
                Tool::Nodes => "tool.nodes",
                Tool::Line => "tool.line",
                Tool::Column => "tool.column",
                Tool::Fill => "tool.fill",
                Tool::Shapes => "tool.shapes",
                Tool::Measure => "tool.measure",
            },
            Self::OpenLettering => "command.open_lettering",
            Self::OpenApplique => "command.open_applique",
            Self::MoreFonts => "command.more_fonts",
            Self::OpenMultiHoop => "command.open_multi_hoop",
            Self::OpenProduction => "command.open_production",
            Self::OpenSend => "command.open_send",
            Self::OpenQueue => "command.open_queue",
            Self::OpenPrint => "command.open_print",
            Self::OpenHome => "command.open_home",
            Self::OpenLibrary => "command.open_library",
            Self::OpenConvert => "command.open_convert",
            Self::OpenHistory => "command.open_history",
            Self::OpenSettings => "command.open_settings",
        }
    }

    /// Translated label.
    #[must_use]
    pub fn label(self, app: &RicuciApp) -> String {
        match self {
            Self::New => tr("command.new").to_owned(),
            Self::Open => tr("command.open").to_owned(),
            Self::Save => tr("command.save").to_owned(),
            Self::SaveAs => tr("command.save_as").to_owned(),
            Self::Export => tr("command.export").to_owned(),
            Self::Undo => tr("command.undo").to_owned(),
            Self::Redo => tr("command.redo").to_owned(),
            Self::Delete => tr("command.delete").to_owned(),
            Self::Duplicate => tr("command.duplicate").to_owned(),
            Self::Copy => tr("command.copy").to_owned(),
            Self::Paste => tr("command.paste").to_owned(),
            Self::SelectAll => tr("command.select_all").to_owned(),
            Self::Deselect => tr("command.deselect").to_owned(),
            Self::MirrorHorizontal => tr("command.mirror_horizontal").to_owned(),
            Self::MirrorVertical => tr("command.mirror_vertical").to_owned(),
            Self::Rotate90 => tr("command.rotate_90").to_owned(),
            Self::Merge => tr("command.merge").to_owned(),
            Self::Subtract => tr("command.subtract").to_owned(),
            Self::View(ViewMode::Realistic) => tr("command.view_realistic").to_owned(),
            Self::View(ViewMode::Stitches) => tr("command.view_stitches").to_owned(),
            Self::View(ViewMode::Outlines) => tr("command.view_outlines").to_owned(),
            Self::ToggleMode => match app.editor.mode {
                Mode::Simple => tr("command.pass_expert").to_owned(),
                Mode::Expert => tr("command.pass_simple").to_owned(),
            },
            Self::ToggleTheme => {
                if ui_theme_is_dark(app) {
                    tr("command.theme_light").to_owned()
                } else {
                    tr("command.theme_dark").to_owned()
                }
            }
            Self::TogglePanels => match app.editor.panels {
                PanelStyle::Docked => tr("command.panels_floating").to_owned(),
                PanelStyle::Floating => tr("command.panels_docked").to_owned(),
            },
            Self::Commands => tr("command.commands").to_owned(),
            Self::OpenCheck => tr("command.open_check").to_owned(),
            Self::ToggleDensity => tr("command.toggle_density").to_owned(),
            Self::Fit => tr("command.fit").to_owned(),
            Self::ZoomIn => tr("command.zoom_in").to_owned(),
            Self::ZoomOut => tr("command.zoom_out").to_owned(),
            Self::Tool(tool) => tool_name(tool).to_owned(),
            Self::OpenLettering => tr("command.open_lettering").to_owned(),
            Self::OpenApplique => tr("command.open_applique").to_owned(),
            Self::MoreFonts => tr("command.more_fonts").to_owned(),
            Self::OpenMultiHoop => tr("command.open_multi_hoop").to_owned(),
            Self::OpenProduction => tr("command.open_production").to_owned(),
            Self::OpenSend => tr("command.open_send").to_owned(),
            Self::OpenQueue => tr("command.open_queue").to_owned(),
            Self::OpenPrint => tr("command.open_print").to_owned(),
            Self::OpenHome => tr("command.open_home").to_owned(),
            Self::OpenLibrary => tr("command.open_library").to_owned(),
            Self::OpenConvert => tr("command.open_convert").to_owned(),
            Self::OpenHistory => tr("command.open_history").to_owned(),
            Self::OpenSettings => tr("command.open_settings").to_owned(),
        }
    }

    /// Shortcut text as the palette shows it.
    #[must_use]
    pub const fn shortcut(self) -> Option<&'static str> {
        match self {
            Self::New => Some("Ctrl+N"),
            Self::Open => Some("Ctrl+O"),
            Self::Save => Some("Ctrl+S"),
            Self::SaveAs => Some("Ctrl+Maiusc+S"),
            Self::Undo => Some("Ctrl+Z"),
            Self::Redo => Some("Ctrl+Maiusc+Z"),
            Self::Delete => Some("Canc"),
            Self::Duplicate => Some("Ctrl+D"),
            Self::Copy => Some("Ctrl+C"),
            Self::Paste => Some("Ctrl+V"),
            Self::SelectAll => Some("Ctrl+A"),
            Self::Merge => Some("Ctrl+J"),
            Self::View(ViewMode::Realistic) => Some("1"),
            Self::View(ViewMode::Stitches) => Some("2"),
            Self::View(ViewMode::Outlines) => Some("3"),
            Self::ToggleMode => Some("Maiusc+E"),
            Self::ToggleTheme => Some("Maiusc+T"),
            Self::TogglePanels => Some("Maiusc+P"),
            Self::Commands => Some("Ctrl+K"),
            Self::OpenCheck => Some("Ctrl+Maiusc+C"),
            Self::ToggleDensity => Some("D"),
            Self::Fit => Some("Ctrl+0"),
            Self::ZoomIn => Some("Ctrl++"),
            Self::ZoomOut => Some("Ctrl+\u{2212}"),
            Self::Tool(tool) => Some(tool_key(tool)),
            Self::OpenLettering => Some("T"),
            Self::OpenApplique => Some("P"),
            Self::OpenMultiHoop => Some("G"),
            Self::OpenSend => Some("Ctrl+Invio"),
            Self::OpenLibrary => Some("L"),
            Self::OpenSettings => Some("Ctrl+,"),
            Self::OpenHome | Self::OpenConvert | Self::OpenHistory => None,
            Self::Export
            | Self::Deselect
            | Self::MirrorHorizontal
            | Self::MirrorVertical
            | Self::Rotate90
            | Self::Subtract
            | Self::MoreFonts
            | Self::OpenProduction
            | Self::OpenQueue
            | Self::OpenPrint => None,
        }
    }

    /// Tooltip of the command when it has one.
    #[must_use]
    pub fn hint(self) -> Option<&'static str> {
        match self {
            Self::Subtract => Some(tr("command.subtract_hint")),
            _ => None,
        }
    }

    /// `Ok(())` when the action is available, or the reason why it is off.
    ///
    /// # Errors
    ///
    /// The [`Disabled`] reason when the action cannot run now.
    pub fn enabled(self, app: &RicuciApp) -> Result<(), Disabled> {
        match self {
            Self::Undo => match app.editor.undo_kind() {
                Some(_) => Ok(()),
                None => Err(Disabled::NothingToUndo),
            },
            Self::Redo => match app.editor.redo_kind() {
                Some(_) => Ok(()),
                None => Err(Disabled::NothingToRedo),
            },
            Self::Delete
            | Self::Duplicate
            | Self::Copy
            | Self::MirrorHorizontal
            | Self::MirrorVertical
            | Self::Rotate90
            | Self::Deselect => {
                if app.editor.selection().is_empty() {
                    Err(Disabled::NoSelection)
                } else {
                    Ok(())
                }
            }
            Self::Paste => {
                if app.clipboard.is_empty() {
                    Err(Disabled::EmptyClipboard)
                } else {
                    Ok(())
                }
            }
            Self::SelectAll
            | Self::Export
            | Self::OpenMultiHoop
            | Self::OpenProduction
            | Self::OpenSend
            | Self::OpenPrint => {
                if app.editor.document().objects.is_empty() {
                    Err(Disabled::EmptyDesign)
                } else {
                    Ok(())
                }
            }
            Self::Tool(tool) => {
                if tool.available_in(app.editor.mode) {
                    Ok(())
                } else {
                    Err(Disabled::ExpertOnly)
                }
            }
            Self::Merge => {
                if app.editor.mode != Mode::Expert {
                    Err(Disabled::ExpertOnly)
                } else {
                    app.editor.joins().merge
                }
            }
            Self::Subtract => {
                if app.editor.mode != Mode::Expert {
                    Err(Disabled::ExpertOnly)
                } else {
                    app.editor.joins().subtract
                }
            }
            Self::New
            | Self::Open
            | Self::Save
            | Self::SaveAs
            | Self::View(_)
            | Self::ToggleMode
            | Self::ToggleTheme
            | Self::TogglePanels
            | Self::Commands
            | Self::OpenCheck
            | Self::ToggleDensity
            | Self::Fit
            | Self::ZoomIn
            | Self::ZoomOut
            | Self::OpenLettering
            | Self::OpenApplique
            | Self::MoreFonts
            | Self::OpenQueue
            | Self::OpenHome
            | Self::OpenLibrary
            | Self::OpenConvert
            | Self::OpenHistory
            | Self::OpenSettings => Ok(()),
        }
    }

    /// Runs the action on `app`.
    pub fn run(self, app: &mut RicuciApp, ctx: &egui::Context) {
        if self.enabled(app).is_err() {
            return;
        }
        match self {
            Self::New => app.request_new(ctx),
            Self::Open => app.request_open(ctx),
            Self::Save => app.save_native(ctx, false),
            Self::SaveAs => app.save_native(ctx, true),
            Self::Export => app.export_menu_open = true,
            Self::Undo => {
                let _ = app.editor.undo();
                app.clear_undo_notice();
            }
            Self::Redo => {
                let _ = app.editor.redo();
                app.clear_undo_notice();
            }
            Self::Delete => {
                let ids = app.editor.selection().to_vec();
                app.execute_command(Command::RemoveObjects { ids }, CommandKind::Remove);
            }
            Self::Merge => {
                let ids = app.editor.selection().to_vec();
                if let Ok(command) = merge_from_selection(app.editor.document(), &ids) {
                    app.execute_command(command, CommandKind::Merge);
                }
            }
            Self::Subtract => {
                let ids = app.editor.selection().to_vec();
                if let Ok(command) = subtract_from_selection(app.editor.document(), &ids) {
                    app.execute_command(command, CommandKind::Subtract);
                }
            }
            Self::Duplicate => duplicate_selection(app),
            Self::Copy => {
                let doc = app.editor.document();
                app.clipboard = app
                    .editor
                    .selection()
                    .iter()
                    .filter_map(|&id| doc.object(id).cloned())
                    .collect();
                app.paste_count = 0;
            }
            Self::Paste => paste_clipboard(app),
            Self::SelectAll => {
                let ids: Vec<_> = app
                    .editor
                    .document()
                    .objects
                    .iter()
                    .map(|object| object.id)
                    .collect();
                app.editor.set_selection(ids);
            }
            Self::OpenLettering => app.page = crate::pages::Page::Lettering,
            Self::OpenApplique => app.page = crate::pages::Page::Applique,
            Self::OpenMultiHoop => app.page = crate::pages::Page::MultiHoop,
            Self::OpenProduction => app.page = crate::pages::Page::Production,
            Self::OpenSend => app.page = crate::pages::Page::Send,
            Self::OpenQueue => app.page = crate::pages::Page::Queue,
            Self::OpenPrint => app.page = crate::pages::Page::Print,
            Self::OpenHome => app.page = crate::pages::Page::Home,
            Self::OpenLibrary => app.page = crate::pages::Page::Library,
            Self::OpenConvert => app.page = crate::pages::Page::Convert,
            Self::OpenHistory => app.page = crate::pages::Page::History,
            Self::OpenSettings => app.page = crate::pages::Page::Settings,
            Self::MoreFonts => app.fonts_online.open_dialog(),
            Self::Deselect => app.editor.clear_selection(),
            Self::MirrorHorizontal => {
                transform_selection(app, |center| TransformOp::Mirror {
                    axis: MirrorAxis::Horizontal,
                    center,
                });
            }
            Self::MirrorVertical => {
                transform_selection(app, |center| TransformOp::Mirror {
                    axis: MirrorAxis::Vertical,
                    center,
                });
            }
            Self::Rotate90 => {
                transform_selection(app, |center| TransformOp::Rotate { center, deg: 90.0 });
            }
            Self::View(view) => app.canvas.view = view,
            Self::ToggleMode => {
                let next = match app.editor.mode {
                    Mode::Simple => Mode::Expert,
                    Mode::Expert => Mode::Simple,
                };
                app.set_mode(next);
            }
            Self::ToggleTheme => {
                if ui_theme_is_dark(app) {
                    ctx.set_theme(egui::ThemePreference::Light);
                } else {
                    ctx.set_theme(egui::ThemePreference::Dark);
                }
            }
            Self::TogglePanels => {
                app.editor.panels = match app.editor.panels {
                    PanelStyle::Docked => PanelStyle::Floating,
                    PanelStyle::Floating => PanelStyle::Docked,
                };
            }
            Self::Commands => app.palette.open(),
            Self::OpenCheck => {
                if app.editor.mode == Mode::Simple {
                    app.set_mode(Mode::Expert);
                }
                app.open_check();
            }
            Self::ToggleDensity => app.toggle_density_map(),
            Self::Fit => app.fit(),
            Self::ZoomIn => app.zoom_about_center(ZOOM_STEP),
            Self::ZoomOut => app.zoom_about_center(1.0 / ZOOM_STEP),
            Self::Tool(tool) => app.editor.tool = tool,
        }
    }
}

/// Whether the interface currently draws with the dark theme.
fn ui_theme_is_dark(app: &RicuciApp) -> bool {
    app.theme_is_dark
}

fn duplicate_selection(app: &mut RicuciApp) {
    let doc = app.editor.document();
    let mut objects: Vec<Object> = app
        .editor
        .selection()
        .iter()
        .filter_map(|&id| doc.object(id).cloned())
        .collect();
    if objects.is_empty() {
        return;
    }
    let new_ids = doc.new_ids(objects.len());
    for (object, &id) in objects.iter_mut().zip(&new_ids) {
        object.id = id;
    }
    let index = doc.objects.len();
    if app.execute_command(
        Command::AddObjects { index, objects },
        CommandKind::Duplicate,
    ) {
        app.editor.set_selection(new_ids);
    }
}

fn paste_clipboard(app: &mut RicuciApp) {
    if app.clipboard.is_empty() {
        return;
    }
    let step = app.paste_count.saturating_add(1);
    let offset = Vec2::new(2.0 * f64::from(step), -2.0 * f64::from(step));
    let doc = app.editor.document();
    let new_ids = doc.new_ids(app.clipboard.len());
    let mut objects = app.clipboard.clone();
    for (object, &id) in objects.iter_mut().zip(&new_ids) {
        object.id = id;
    }
    let index = doc.objects.len();
    let command = Command::Batch(vec![
        Command::AddObjects { index, objects },
        Command::Transform {
            ids: new_ids.clone(),
            op: TransformOp::Translate(offset),
        },
    ]);
    if app.execute_command(command, CommandKind::Paste) {
        app.paste_count = step;
        app.editor.set_selection(new_ids);
    }
}

fn transform_selection<F>(app: &mut RicuciApp, op: F)
where
    F: FnOnce(Vec2) -> TransformOp,
{
    let ids = app.editor.selection().to_vec();
    if ids.is_empty() {
        return;
    }
    let center = app
        .editor
        .bounds_of(&ids)
        .map_or(Vec2::ZERO, |bounds| bounds.center());
    let operation = op(center);
    let kind = match operation {
        TransformOp::Translate(_) => CommandKind::Move,
        TransformOp::Scale { .. } => CommandKind::Scale,
        TransformOp::Rotate { .. } => CommandKind::Rotate,
        TransformOp::Mirror { .. } => CommandKind::Mirror,
    };
    app.execute_command(Command::Transform { ids, op: operation }, kind);
}

/// Shortcut letter of a tool action, for the keyboard handler.
#[must_use]
pub fn tool_from_key(key: egui::Key) -> Option<Tool> {
    use egui::Key;
    let tool = match key {
        Key::V => Tool::Select,
        Key::H => Tool::Pan,
        Key::A => Tool::Nodes,
        Key::R => Tool::Line,
        Key::S => Tool::Column,
        Key::F => Tool::Fill,
        Key::U => Tool::Shapes,
        Key::M => Tool::Measure,
        _ => return None,
    };
    Some(tool)
}

/// Label of an undo step: «Sposta», «Elimina», ….
#[must_use]
pub fn undo_step_text(kind: CommandKind) -> &'static str {
    match kind {
        CommandKind::Add => tr("undo.add"),
        CommandKind::Duplicate => tr("undo.duplicate"),
        CommandKind::Paste => tr("undo.paste"),
        CommandKind::Remove => tr("undo.remove"),
        CommandKind::Move => tr("undo.move"),
        CommandKind::Scale => tr("undo.scale"),
        CommandKind::Rotate => tr("undo.rotate"),
        CommandKind::Mirror => tr("undo.mirror"),
        CommandKind::EditNodes => tr("undo.edit_nodes"),
        CommandKind::Stitch => tr("undo.stitch"),
        CommandKind::Quality => tr("undo.quality"),
        CommandKind::Thread => tr("undo.thread"),
        CommandKind::Rename => tr("undo.rename"),
        CommandKind::Reorder => tr("undo.reorder"),
        CommandKind::Hoop => tr("undo.hoop"),
        CommandKind::Contours => tr("undo.contours"),
        CommandKind::Holes => tr("undo.holes"),
        CommandKind::Merge => tr("undo.merge"),
        CommandKind::Subtract => tr("undo.subtract"),
        CommandKind::Settings => tr("undo.settings"),
        CommandKind::Production => tr("undo.production"),
        CommandKind::Fix => tr("undo.fix"),
        CommandKind::FixAll => tr("undo.fix_all"),
        CommandKind::Text => tr("undo.text"),
        CommandKind::Restore => tr("undo.restore"),
        CommandKind::Edit => tr("undo.edit"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::StartOptions;
    use crate::i18n::{IT_TOML, parse_catalog};
    use std::collections::BTreeSet;

    fn test_app() -> RicuciApp {
        let ctx = egui::Context::default();
        RicuciApp::new(&ctx, StartOptions::default(), None)
    }

    #[test]
    fn every_action_has_a_text_and_its_key_is_in_the_catalogue() {
        let app = test_app();
        let catalog = parse_catalog(IT_TOML).expect("the catalogue parses");
        for action in Action::all() {
            let label = action.label(&app);
            assert!(!label.is_empty(), "{action:?}");
            assert_ne!(label, action.label_key(&app), "{action:?}");
            let key = action.label_key(&app);
            assert!(catalog.contains_key(key), "{action:?}: missing `{key}`");
            assert_eq!(catalog.get(key).map(String::as_str), Some(label.as_str()));
        }
    }

    #[test]
    fn shortcuts_are_unique() {
        let mut seen = BTreeSet::new();
        for action in Action::all() {
            if let Some(shortcut) = action.shortcut() {
                assert!(!shortcut.is_empty(), "{action:?}");
                assert!(
                    seen.insert(shortcut),
                    "shortcut `{shortcut}` used twice ({action:?})"
                );
            }
        }
    }

    #[test]
    fn disabled_reasons_are_in_the_catalogue() {
        let catalog = parse_catalog(IT_TOML).expect("the catalogue parses");
        for reason in [
            Disabled::NothingToUndo,
            Disabled::NothingToRedo,
            Disabled::NoSelection,
            Disabled::EmptyClipboard,
            Disabled::EmptyDesign,
            Disabled::ExpertOnly,
        ] {
            assert!(catalog.contains_key(reason.key()), "{reason:?}");
            assert!(!reason.text().is_empty());
        }
    }
}
