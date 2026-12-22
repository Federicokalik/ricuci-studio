// SPDX-License-Identifier: AGPL-3.0-or-later

//! Fonts from the open font libraries and from the user's computer
//! (ADR 0021): consent per library, download only on a click, checks
//! before reading, cache by digest (desktop folder, IndexedDB on the web).
//! The only network code of the app. P7 slice N.
