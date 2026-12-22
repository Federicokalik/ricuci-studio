// SPDX-License-Identifier: AGPL-3.0-or-later

//! The file dialog for a font of the user's computer (ADR 0021, point 7),
//! built like the dialogs of [`crate::files`]: a thread on the desktop,
//! `spawn_local` in the browser.

#[cfg(not(target_arch = "wasm32"))]
use std::sync::Arc;
use std::sync::mpsc::Sender;

use ricuci_text::MAX_FONT_BYTES;

use super::{Event, FontProblem, Waker};
use crate::i18n::tr;

const EXTENSIONS: [&str; 2] = ["ttf", "otf"];

/// A file the user chose.
#[derive(Debug)]
pub struct PickedFile {
    /// Name without the extension: the family of a font that has no name.
    pub stem: String,
    /// Its bytes, at most [`MAX_FONT_BYTES`], not checked yet.
    pub bytes: Vec<u8>,
}

/// Opens the dialog; the answer is one [`Event::Picked`].
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn pick(tx: Sender<Event>, waker: Waker, parent: Option<Arc<crate::files::ParentHook>>) {
    use super::cache::{ReadProblem, read_capped};

    std::thread::spawn(move || {
        let dialog = rfd::FileDialog::new().add_filter(tr("fonts.filter_name"), &EXTENSIONS);
        let dialog = match &parent {
            Some(attach) => attach(dialog),
            None => dialog,
        };
        let picked = dialog.pick_file().map(|path| {
            read_capped(&path, MAX_FONT_BYTES)
                .map(|bytes| PickedFile {
                    stem: stem(&crate::files::file_name_of_path(&path)),
                    bytes,
                })
                .map_err(|problem| match problem {
                    ReadProblem::TooLarge => FontProblem::TooLarge,
                    ReadProblem::Unreadable => FontProblem::Unreadable,
                })
        });
        let _ = tx.send(Event::Picked(picked));
        waker.wake();
    });
}

/// Opens the dialog; the answer is one [`Event::Picked`].
#[cfg(target_arch = "wasm32")]
pub(super) fn pick(tx: Sender<Event>, waker: Waker) {
    wasm_bindgen_futures::spawn_local(async move {
        let handle = rfd::AsyncFileDialog::new()
            .add_filter(tr("fonts.filter_name"), &EXTENSIONS)
            .pick_file()
            .await;
        let picked = match handle {
            None => None,
            // The browser gives the size: refuse before reading.
            Some(handle) if handle.inner().size() > MAX_FONT_BYTES as f64 => {
                Some(Err(FontProblem::TooLarge))
            }
            Some(handle) => Some(Ok(PickedFile {
                stem: stem(&handle.file_name()),
                bytes: handle.read().await,
            })),
        };
        let _ = tx.send(Event::Picked(picked));
        waker.wake();
    });
}

fn stem(file_name: &str) -> String {
    file_name
        .rsplit_once('.')
        .map_or(file_name, |(stem, _)| stem)
        .to_owned()
}
