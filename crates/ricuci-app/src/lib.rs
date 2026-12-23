// SPDX-License-Identifier: AGPL-3.0-or-later

//! Ricuci Studio user interface (ADR 0003).
//!
//! The same code runs natively (`eframe::run_native`) and in the browser
//! (`eframe::WebRunner`). This crate holds UI state, input and drawing only: it
//! calls the core crates and contains no stitch or format algorithms.
//!
//! Every user-facing text goes through [`i18n::tr`].

pub mod actions;
pub mod app;
pub mod bench;
pub mod bench_design;
pub mod camera;
pub mod canvas;
pub mod convert;
pub mod density;
pub mod document;
pub mod editor;
pub mod files;
pub mod fonts;
pub mod fonts_online;
pub mod format;
pub mod frame_stats;
pub mod i18n;
pub mod icons;
pub mod jobs;
pub mod library;
pub mod machines;
pub mod mesh;
pub mod pages;
pub mod palette;
pub mod panels;
pub mod queue;
pub mod render;
pub mod send;
pub mod settings;
pub mod sheet_view;
pub(crate) mod stored;
pub mod theme;
pub mod threads;
pub mod trama;
pub mod versions;
pub mod view;

pub use app::{RicuciApp, StartOptions};
