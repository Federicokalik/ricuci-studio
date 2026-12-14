// SPDX-License-Identifier: AGPL-3.0-or-later

//! Ricuci Studio user interface (ADR 0003).
//!
//! The same code runs natively (`eframe::run_native`) and in the browser
//! (`eframe::WebRunner`). This crate holds UI state, input and drawing only: it
//! calls the core crates and contains no stitch or format algorithms.
//!
//! Every user-facing text goes through [`i18n::tr`].

pub mod app;
pub mod camera;
pub mod canvas;
pub mod fonts;
pub mod format;
pub mod i18n;
pub mod theme;

pub use app::{RicuciApp, StartOptions};
