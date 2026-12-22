// SPDX-License-Identifier: AGPL-3.0-or-later

//! Fonts from the libraries and from the computer (ADR 0021): consent, hosts,
//! digests, cache and the window «Altri caratteri». No network: a fake client
//! answers, and counts what it was asked.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use eframe::egui::{self, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use ricuci_app::editor::Editor;
use ricuci_app::fonts_online::cache::{CachedFont, FontCache, Lookup};
use ricuci_app::fonts_online::consent::Consent;
use ricuci_app::fonts_online::http::{Collector, FetchRequest, Fetcher, Payload, Reply};
use ricuci_app::fonts_online::{FontProblem, FontState, FontsOnline};
use ricuci_app::i18n::{tr, tr_args};
use ricuci_app::{RicuciApp, StartOptions, theme};
use ricuci_doc::{
    BuiltinFont, Font, FontDigest, FontRef, Object, ObjectBody, Placement, SatinFillParams,
    TextLayout, TextObject, TextSpec, TextStitch, Vec2,
};
use ricuci_text::catalog::{self, License, SourceId};
use ricuci_text::{Category, MAX_FONT_BYTES};

/// What the fake client does with a request.
type Answer = Box<dyn Fn(&str) -> Option<Result<Vec<u8>, FontProblem>>>;

/// The requests the fake client received, and those it has not answered.
#[derive(Default)]
struct Log {
    urls: Vec<String>,
    waiting: Vec<(Arc<AtomicBool>, Reply)>,
}

struct FakeFetcher {
    log: Rc<RefCell<Log>>,
    answer: Answer,
}

impl Fetcher for FakeFetcher {
    fn fetch(&self, request: FetchRequest, cancel: Arc<AtomicBool>, reply: Reply) {
        self.log.borrow_mut().urls.push(request.url().to_owned());
        match (self.answer)(request.url()) {
            Some(result) => reply(result),
            None => self.log.borrow_mut().waiting.push((cancel, reply)),
        }
    }
}

fn with_cache(answer: Answer, cache: FontCache) -> (FontsOnline, Rc<RefCell<Log>>) {
    let log = Rc::new(RefCell::new(Log::default()));
    let fetcher = FakeFetcher {
        log: Rc::clone(&log),
        answer,
    };
    let fonts = FontsOnline::with_parts(Box::new(fetcher), Consent::session(), cache);
    (fonts, log)
}

fn fake(answer: Answer) -> (FontsOnline, Rc<RefCell<Log>>) {
    with_cache(answer, FontCache::session())
}

/// A folder of its own for a test, deleted at the end.
struct TempFolder(PathBuf);

impl TempFolder {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("ricuci-fonts-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn files(&self) -> Vec<String> {
        let mut names: Vec<_> = std::fs::read_dir(&self.0)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }
}

impl Drop for TempFolder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn caveat() -> Vec<u8> {
    BuiltinFont::Caveat.bytes().to_vec()
}

const CDN_URL: &str = "https://cdn.jsdelivr.net/fontsource/fonts/caveat@5.2.8/latin-400-normal.ttf";

/// A Fontsource reference as a document has it.
fn library_ref(url: &str) -> FontRef {
    FontRef::Library {
        source: SourceId::Fontsource,
        key: "caveat".into(),
        family: "Caveat".into(),
        url: url.into(),
        digest: FontDigest::of(BuiltinFont::Caveat.bytes()),
    }
}

fn cached_caveat() -> CachedFont {
    CachedFont {
        reference: library_ref(CDN_URL),
        category: Some(Category::Handwriting),
        license: Some(License::Ofl11),
    }
}

fn font() -> Font {
    Font::from_bytes(Arc::from(caveat())).unwrap()
}

fn editor_with_text(font: FontRef) -> Editor {
    let mut editor = Editor::new();
    let id = editor.document().new_ids(1)[0];
    editor
        .add_object(Object {
            id,
            name: "Testo 1".into(),
            thread: None,
            body: ObjectBody::Text(TextObject {
                spec: TextSpec {
                    text: "Ada".into(),
                    font,
                    height_mm: 20.0,
                    spacing_mm: 0.0,
                    kerning: true,
                    layout: TextLayout::Line { curvature: 0.0 },
                    tie_letters: true,
                },
                stitch: TextStitch::Satin(SatinFillParams::default()),
                placement: Placement {
                    origin: Vec2::ZERO,
                    angle_deg: 0.0,
                },
            }),
        })
        .unwrap();
    editor
}

/// One frame at `time` seconds.
fn frame(ctx: &egui::Context, time: f64, fonts: &mut FontsOnline, editor: &mut Editor) {
    let input = egui::RawInput {
        time: Some(time),
        ..egui::RawInput::default()
    };
    let mut output = ctx.run_ui(input, |ui| fonts.poll(ui.ctx(), editor));
    output.textures_delta.clear();
}

fn poll(fonts: &mut FontsOnline, editor: &mut Editor) {
    frame(&egui::Context::default(), 0.0, fonts, editor);
}

#[test]
fn without_consent_no_request_starts() {
    let (mut fonts, log) = fake(Box::new(|_| Some(Ok(caveat()))));
    let mut editor = Editor::new();
    let font = library_ref(CDN_URL);

    fonts.redownload(&font);
    poll(&mut fonts, &mut editor);
    assert!(log.borrow().urls.is_empty());
    assert!(fonts.is_open(), "the window asks for the consent");
    assert_eq!(fonts.state(&font), FontState::Missing);

    // The consent is for one library only.
    fonts.accept(SourceId::GoogleFonts);
    fonts.redownload(&font);
    assert!(log.borrow().urls.is_empty());

    fonts.accept(SourceId::Fontsource);
    fonts.redownload(&font);
    assert_eq!(log.borrow().urls, [CDN_URL]);
}

#[test]
fn revoking_stops_the_running_requests_and_the_next_ones() {
    let (mut fonts, log) = fake(Box::new(|_| None));
    let mut editor = Editor::new();
    let font = library_ref(CDN_URL);
    fonts.accept(SourceId::Fontsource);
    fonts.redownload(&font);
    assert_eq!(fonts.state(&font), FontState::Busy);
    fonts.redownload(&font);
    assert_eq!(log.borrow().urls.len(), 1, "one request at a time");

    fonts.revoke(SourceId::Fontsource);
    let (cancel, reply) = log.borrow_mut().waiting.remove(0);
    assert!(cancel.load(Ordering::Acquire));
    reply(Ok(caveat()));
    poll(&mut fonts, &mut editor);
    assert_eq!(fonts.state(&font), FontState::Missing, "a late answer");

    fonts.redownload(&font);
    assert_eq!(log.borrow().urls.len(), 1);
}

#[test]
fn the_consent_is_saved_and_revoked_in_its_file() {
    let folder = TempFolder::new();
    let given = |source| Consent::in_folder(&folder.0).is_given(source);
    assert!(!given(SourceId::Fontsource));
    assert!(Consent::in_folder(&folder.0).give(SourceId::Fontsource));
    assert!(given(SourceId::Fontsource));
    assert!(!given(SourceId::GoogleFonts));
    assert_eq!(folder.files(), ["fonts-consent.json"]);
    assert!(Consent::in_folder(&folder.0).revoke(SourceId::Fontsource));
    assert!(!given(SourceId::Fontsource));
}

#[test]
fn a_url_of_a_document_that_is_not_of_the_library_is_never_asked_for() {
    for url in [
        // The attacks of the security review.
        "https://cdn.jsdelivr.net/gh/attacker/repo@1.0.0/latin-400-normal.ttf",
        "https://cdn.jsdelivr.net/fontsource/fonts/caveat@5.2.8/../../../npm/evil@1/x.ttf",
        "https://cdn.jsdelivr.net/fontsource/fonts/caveat@5.2.8/latin-400-normal.ttf?who=me",
        "https://cdn.jsdelivr.net/fontsource/fonts/arvo@5.2.8/latin-400-normal.ttf",
        "http://cdn.jsdelivr.net/a.ttf",
        "https://cdn.jsdelivr.net:444/a.ttf",
        "https://me@cdn.jsdelivr.net/a.ttf",
        "https://cdn.jsdelivr.net.evil.example/a.ttf",
        "https://raw.githubusercontent.com/a.ttf",
    ] {
        let (mut fonts, log) = fake(Box::new(|_| Some(Ok(caveat()))));
        fonts.accept(SourceId::Fontsource);
        let font = library_ref(url);
        fonts.redownload(&font);
        assert!(log.borrow().urls.is_empty(), "{url}");
        assert_eq!(fonts.state(&font), FontState::Failed(FontProblem::Host));
    }
}

/// A Google Fonts reference as a document has it.
fn google_ref(key: &str, url: String) -> FontRef {
    FontRef::Library {
        source: SourceId::GoogleFonts,
        key: key.into(),
        family: "Caveat".into(),
        url,
        digest: FontDigest::of(BuiltinFont::Caveat.bytes()),
    }
}

#[test]
fn a_google_font_is_downloaded_again_only_from_the_shipped_list() {
    let list = catalog::google_fonts().unwrap();
    let entry = list.iter().find(|e| e.family == "Caveat").unwrap();
    let ours = catalog::google_fonts_file(entry).unwrap().url;
    let attack = "https://raw.githubusercontent.com/attacker/repo/main/x.ttf".to_owned();
    for (key, url) in [
        (entry.key.as_str(), attack.clone()),
        (entry.key.as_str(), format!("{ours}?who=me")),
        ("attacker/x.ttf", attack),
        ("attacker/x.ttf", ours.clone()),
    ] {
        let (mut fonts, log) = fake(Box::new(|_| Some(Ok(caveat()))));
        fonts.accept(SourceId::GoogleFonts);
        let font = google_ref(key, url);
        fonts.redownload(&font);
        assert!(log.borrow().urls.is_empty(), "{font:?}");
        assert_eq!(fonts.state(&font), FontState::Failed(FontProblem::Host));
    }

    // A document made with the list of another commit gets our file.
    let other = ours.replace(catalog::GOOGLE_FONTS_COMMIT, &"0".repeat(40));
    let (mut fonts, log) = fake(Box::new(|_| Some(Ok(caveat()))));
    fonts.accept(SourceId::GoogleFonts);
    let font = google_ref(&entry.key, other);
    fonts.redownload(&font);
    poll(&mut fonts, &mut Editor::new());
    assert_eq!(log.borrow().urls, [ours]);
    assert_eq!(fonts.state(&font), FontState::Ready);
}

/// A server that answers 301 with a `Location`: the rules of the real client
/// ([`Collector`]) on its answer. The real client over a transport in memory
/// is tested next to its code.
#[test]
fn a_redirect_is_an_error_and_nothing_else_is_asked_for() {
    let (mut fonts, log) = fake(Box::new(|url| {
        let mut collector = Collector::new(SourceId::Fontsource, Payload::Font);
        let location = b"https://evil.example/x.ttf";
        Some(
            collector
                .header(url, 301, None)
                .and_then(|()| collector.chunk(location))
                .map(|()| collector.finish()),
        )
    }));
    let font = library_ref(CDN_URL);
    fonts.accept(SourceId::Fontsource);
    fonts.redownload(&font);
    poll(&mut fonts, &mut Editor::new());
    assert_eq!(fonts.state(&font), FontState::Failed(FontProblem::Redirect));
    assert_eq!(log.borrow().urls, [CDN_URL]);
    assert_eq!(
        FontProblem::Redirect.text(),
        "Il sito rimanda a un altro indirizzo: non lo seguo."
    );
}

#[test]
fn an_index_changed_by_hand_shows_only_what_the_app_can_write() {
    let folder = TempFolder::new();
    FontCache::in_folder(&folder.0).store(cached_caveat(), font());
    let path = folder.0.join("index.json");
    let good = std::fs::read_to_string(&path).unwrap();
    let one = good
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_owned();
    let digest = font().digest().to_hex();
    let other = |n: u8| FontDigest::of(&[n]).to_hex();
    let long = one
        .replace(&digest, &other(1))
        .replace("\"Caveat\"", &format!("\"{}\"", "a".repeat(1_000_000)));
    let elsewhere = one
        .replace(&digest, &other(2))
        .replace("/fontsource/fonts/", "/gh/attacker/");
    assert!(long.len() > 1_000_000 && elsewhere.contains("attacker"));
    std::fs::write(&path, format!("[{long},{one},{elsewhere}]")).unwrap();
    assert_eq!(FontCache::in_folder(&folder.0).list(), [cached_caveat()]);
}

#[test]
fn a_font_downloaded_again_must_have_the_digest_of_the_document() {
    let font = library_ref(CDN_URL);
    let mut editor = editor_with_text(font.clone());

    let (mut fonts, _) = fake(Box::new(|_| {
        Some(Ok(BuiltinFont::Pacifico.bytes().to_vec()))
    }));
    fonts.accept(SourceId::Fontsource);
    fonts.redownload(&font);
    poll(&mut fonts, &mut editor);
    assert_eq!(
        fonts.state(&font),
        FontState::Failed(FontProblem::Integrity)
    );
    assert!(editor.fonts().get(&font).is_none());

    let (mut fonts, _) = fake(Box::new(|_| Some(Ok(caveat()))));
    fonts.accept(SourceId::Fontsource);
    fonts.redownload(&font);
    poll(&mut fonts, &mut editor);
    assert_eq!(fonts.state(&font), FontState::Ready);
    assert_eq!(editor.fonts().get(&font).unwrap().info().family, "Caveat");

    // Another document gets it too, without a new download.
    let mut other = Editor::new();
    poll(&mut fonts, &mut other);
    assert!(other.fonts().get(&font).is_some());
}

#[test]
fn a_request_ends_after_thirty_seconds() {
    let (mut fonts, log) = fake(Box::new(|_| None));
    let mut editor = Editor::new();
    let ctx = egui::Context::default();
    let font = library_ref(CDN_URL);
    fonts.accept(SourceId::Fontsource);
    frame(&ctx, 100.0, &mut fonts, &mut editor);
    fonts.redownload(&font);
    frame(&ctx, 101.0, &mut fonts, &mut editor);
    frame(&ctx, 130.9, &mut fonts, &mut editor);
    assert_eq!(fonts.state(&font), FontState::Busy);
    frame(&ctx, 131.1, &mut fonts, &mut editor);
    assert_eq!(fonts.state(&font), FontState::Failed(FontProblem::Timeout));
    assert!(log.borrow().waiting[0].0.load(Ordering::Acquire));
}

#[test]
fn the_cache_saves_and_reads_again_with_hexadecimal_names() {
    let folder = TempFolder::new();
    let digest = font().digest();
    // Neither the family nor the URL may reach the disk as a name.
    let entry = CachedFont {
        reference: FontRef::Library {
            source: SourceId::Fontsource,
            key: "caveat".into(),
            family: "..\\..\\evil".into(),
            url: CDN_URL.into(),
            digest,
        },
        ..cached_caveat()
    };
    let mut cache = FontCache::in_folder(&folder.0);
    cache.store(entry.clone(), font());
    assert!(!cache.session_only());
    assert_eq!(folder.files(), [digest.to_hex(), "index.json".to_owned()]);

    let mut again = FontCache::in_folder(&folder.0);
    assert_eq!(again.list(), [entry]);
    let Lookup::Found(found) = again.load(digest) else {
        panic!("the font is in the cache");
    };
    assert_eq!(found.bytes(), font().bytes());
    assert_eq!(found.info().category, Some(Category::Handwriting));

    // Without its index the font is still found.
    std::fs::write(folder.0.join("index.json"), "damaged").unwrap();
    let mut again = FontCache::in_folder(&folder.0);
    assert!(again.list().is_empty());
    assert!(matches!(again.load(digest), Lookup::Found(_)));
}

#[test]
fn a_cached_file_that_is_not_its_name_is_discarded() {
    let folder = TempFolder::new();
    let digest = font().digest();
    FontCache::in_folder(&folder.0).store(cached_caveat(), font());
    std::fs::write(
        folder.0.join(digest.to_hex()),
        BuiltinFont::Pacifico.bytes(),
    )
    .unwrap();

    let mut cache = FontCache::in_folder(&folder.0);
    assert!(matches!(cache.load(digest), Lookup::Missing));
    assert!(cache.list().is_empty());
    assert_eq!(folder.files(), ["index.json"]);
    assert!(FontCache::in_folder(&folder.0).list().is_empty());
}

#[test]
fn a_folder_that_cannot_be_written_leaves_the_font_in_memory() {
    let folder = TempFolder::new();
    let blocked = folder.0.join("file");
    std::fs::write(&blocked, "x").unwrap();
    let mut cache = FontCache::in_folder(Path::new(&blocked));
    cache.store(cached_caveat(), font());
    assert!(cache.session_only());
    assert!(matches!(cache.load(font().digest()), Lookup::Found(_)));
}

#[test]
fn opening_a_document_registers_the_cached_fonts_of_its_texts() {
    let folder = TempFolder::new();
    FontCache::in_folder(&folder.0).store(cached_caveat(), font());
    let (mut fonts, log) = with_cache(Box::new(|_| None), FontCache::in_folder(&folder.0));

    let local = FontRef::Local {
        family: "Caveat".into(),
        digest: font().digest(),
    };
    for reference in [library_ref(CDN_URL), local] {
        let mut editor = editor_with_text(reference.clone());
        fonts.load_cached(&mut editor);
        assert!(editor.fonts().get(&reference).is_some());
    }
    let missing = FontRef::Local {
        family: "Altro".into(),
        digest: FontDigest::of(b"other"),
    };
    let mut editor = editor_with_text(missing.clone());
    fonts.load_cached(&mut editor);
    assert!(editor.fonts().get(&missing).is_none());
    assert_eq!(fonts.state(&missing), FontState::Missing);
    assert!(log.borrow().urls.is_empty(), "no network");
}

#[test]
fn a_font_of_the_computer_is_checked_and_added() {
    let (mut fonts, log) = fake(Box::new(|_| None));
    let mut editor = Editor::new();
    assert_eq!(
        fonts.add_local("nota", b"not a font".to_vec()),
        Err(FontProblem::NotAFont)
    );
    assert_eq!(
        fonts.add_local("grande", vec![0; MAX_FONT_BYTES + 1]),
        Err(FontProblem::TooLarge)
    );
    let cached = fonts.add_local("Mio carattere", caveat()).unwrap();
    assert!(matches!(cached.reference, FontRef::Local { .. }));
    assert!(!cached.family().is_empty());
    poll(&mut fonts, &mut editor);
    assert!(editor.fonts().get(&cached.reference).is_some());
    assert!(log.borrow().urls.is_empty());
}

#[test]
fn a_google_font_arrives_to_the_editor_with_its_reference() {
    let (mut fonts, log) = fake(Box::new(|_| Some(Ok(caveat()))));
    let mut editor = Editor::new();
    let list = catalog::google_fonts().unwrap();
    let entry = list.iter().find(|e| e.family == "Caveat").unwrap();

    fonts.download(entry);
    assert!(log.borrow().urls.is_empty(), "no consent yet");
    fonts.accept(SourceId::GoogleFonts);
    fonts.download(entry);
    poll(&mut fonts, &mut editor);

    let url = catalog::google_fonts_file(entry).unwrap().url;
    assert_eq!(log.borrow().urls, [url.as_str()]);
    let reference = FontRef::Library {
        source: SourceId::GoogleFonts,
        key: entry.key.clone(),
        family: "Caveat".into(),
        url,
        digest: font().digest(),
    };
    let added = editor.fonts().get(&reference).unwrap();
    assert_eq!(added.info().category, Some(Category::Handwriting));
}

#[test]
fn a_google_font_with_another_content_is_refused() {
    let (mut fonts, _) = fake(Box::new(|_| {
        Some(Ok(BuiltinFont::Pacifico.bytes().to_vec()))
    }));
    let mut editor = Editor::new();
    let list = catalog::google_fonts().unwrap();
    let entry = list.iter().find(|e| e.family == "Caveat").unwrap();
    fonts.accept(SourceId::GoogleFonts);
    fonts.download(entry);
    poll(&mut fonts, &mut editor);
    let digest = FontDigest::of(BuiltinFont::Pacifico.bytes());
    assert!(!editor.fonts().contains(&digest));
}

/// The answers of Fontsource for a list with Caveat and a slab.
fn fontsource(url: &str) -> Option<Result<Vec<u8>, FontProblem>> {
    let font = |id: &str, family: &str, category: &str| {
        format!(
            r#"{{"id":"{id}","family":"{family}","subsets":["latin"],"weights":[400],
               "styles":["normal"],"category":"{category}","license":"OFL-1.1","type":"google"}}"#
        )
    };
    Some(match url {
        "https://api.fontsource.org/v1/fonts" => Ok(format!(
            "[{},{}]",
            font("caveat", "Caveat", "handwriting"),
            font("arvo", "Arvo", "serif")
        )
        .into_bytes()),
        "https://api.fontsource.org/v1/fonts/caveat" => Ok(format!(
            r#"{{"id":"caveat","family":"Caveat","npmVersion":"5.2.8","variants":
               {{"400":{{"normal":{{"latin":{{"url":{{"ttf":"{CDN_URL}"}}}}}}}}}}}}"#
        )
        .into_bytes()),
        CDN_URL => Ok(caveat()),
        _ => Err(FontProblem::Status(404)),
    })
}

/// The window alone, with the choice it returned.
struct Window {
    fonts: FontsOnline,
    editor: Editor,
    chosen: Option<FontRef>,
}

fn window(fonts: FontsOnline) -> Harness<'static, Window> {
    let state = Window {
        fonts,
        editor: Editor::new(),
        chosen: None,
    };
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1000.0, 760.0))
        .with_max_steps(16)
        .with_context_setup(RicuciApp::install)
        .build_ui_state(
            |ui, state: &mut Window| {
                let ctx = ui.ctx().clone();
                let palette = theme::palette_of(ui);
                state.fonts.poll(&ctx, &mut state.editor);
                if let Some(chosen) = state.fonts.show(&ctx, &palette) {
                    state.chosen = Some(chosen.reference);
                }
            },
            state,
        );
    harness.state_mut().fonts.open_dialog();
    harness.run();
    harness
}

fn click(harness: &mut Harness<'static, Window>, label: &str) {
    harness.get_by_label(label).click();
    harness.run();
}

#[test]
fn the_window_shows_the_tabs_and_the_consent_of_each_library() {
    let (fonts, log) = fake(Box::new(|_| None));
    let mut harness = window(fonts);
    for tab in [
        "Google Fonts",
        "Fontsource",
        tr("fonts.tab_computer"),
        tr("fonts.tab_mine"),
    ] {
        harness.get_by_label(tab);
    }
    for (tab, hosts, terms, privacy) in [
        (
            "Google Fonts",
            &["raw.githubusercontent.com"][..],
            &["docs.github.com"][..],
            "docs.github.com",
        ),
        (
            "Fontsource",
            &["api.fontsource.org", "cdn.jsdelivr.net"],
            &["fontsource.org", "www.jsdelivr.com"],
            "www.jsdelivr.com",
        ),
    ] {
        click(&mut harness, tab);
        for host in hosts {
            harness.get_by_label(host);
        }
        harness.get_by_label(tr("fonts.consent_data"));
        for host in terms {
            harness.get_by_label(&tr_args("fonts.consent_terms", &[("host", host)]));
        }
        harness.get_by_label(&tr_args("fonts.consent_privacy", &[("host", privacy)]));
        harness.get_by_label(tr("fonts.accept"));
    }
    assert!(log.borrow().urls.is_empty());

    click(&mut harness, tr("fonts.decline_name"));
    assert!(!harness.state().fonts.is_open());
    assert!(!harness.state_mut().fonts.has_consent(SourceId::Fontsource));
}

#[test]
fn a_failed_list_says_why_and_is_asked_again_only_on_a_click() {
    let (fonts, log) = fake(Box::new(|_| Some(Err(FontProblem::Network))));
    let mut harness = window(fonts);
    click(&mut harness, "Fontsource");
    click(&mut harness, tr("fonts.accept"));
    harness.get_by_label("Non riesco a scaricare: controlla la connessione.");
    harness.run();
    assert_eq!(log.borrow().urls, ["https://api.fontsource.org/v1/fonts"]);
    click(&mut harness, tr("fonts.retry"));
    assert_eq!(log.borrow().urls.len(), 2);

    click(&mut harness, tr("fonts.revoke"));
    harness.get_by_label(tr("fonts.accept"));
}

#[test]
fn my_fonts_are_filtered_and_chosen() {
    let folder = TempFolder::new();
    let mut cache = FontCache::in_folder(&folder.0);
    cache.store(cached_caveat(), font());
    let pacifico = Font::from_bytes(Arc::from(BuiltinFont::Pacifico.bytes())).unwrap();
    cache.store(
        CachedFont {
            reference: FontRef::Local {
                family: "Pacifico mio".into(),
                digest: pacifico.digest(),
            },
            category: None,
            license: None,
        },
        pacifico,
    );
    let (fonts, _) = with_cache(Box::new(|_| None), FontCache::in_folder(&folder.0));
    let mut harness = window(fonts);
    click(&mut harness, tr("fonts.tab_mine"));
    let caveat = tr_args("fonts.use_name", &[("family", "Caveat")]);
    let mine = tr_args("fonts.use_name", &[("family", "Pacifico mio")]);
    harness.get_by_label(&caveat);
    harness.get_by_label(&mine);

    click(&mut harness, tr("fonts.kind_handwriting"));
    harness.get_by_label(&caveat);
    assert!(harness.query_by_label(&mine).is_none());

    click(&mut harness, &caveat);
    let state = harness.state_mut();
    assert_eq!(state.chosen, Some(library_ref(CDN_URL)));
    assert_eq!(state.fonts.take_chosen(), Some(library_ref(CDN_URL)));
    assert_eq!(state.fonts.take_chosen(), None);
    assert!(!state.fonts.is_open());
}

#[test]
fn a_fontsource_font_is_found_downloaded_and_chosen() {
    let (fonts, log) = fake(Box::new(fontsource));
    let mut harness = window(fonts);
    click(&mut harness, "Fontsource");
    click(&mut harness, tr("fonts.accept"));
    let caveat = tr_args("fonts.download_name", &[("family", "Caveat")]);
    let arvo = tr_args("fonts.download_name", &[("family", "Arvo")]);
    harness.get_by_label(&caveat);

    // The kind and the name filter the list.
    click(&mut harness, tr("fonts.kind_handwriting"));
    assert!(harness.query_by_label(&arvo).is_none());
    click(&mut harness, tr("fonts.all_kinds"));
    harness.get_by_label(tr("fonts.search")).focus();
    harness.run();
    harness.get_by_label(tr("fonts.search")).type_text("arv");
    harness.run();
    harness.get_by_label(&arvo);
    assert!(harness.query_by_label(&caveat).is_none());

    // Its details are not there: the reason is on the row.
    click(&mut harness, &arvo);
    harness.get_by_label("Il sito ha risposto con un errore (404).");

    harness.get_by_label(tr("fonts.search")).focus();
    harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    harness.key_press(Key::Backspace);
    harness.run();
    click(&mut harness, &caveat);
    harness.get_by_label(tr("fonts.downloaded"));
    assert_eq!(log.borrow().urls.last().unwrap(), CDN_URL);

    click(
        &mut harness,
        &tr_args("fonts.use_name", &[("family", "Caveat")]),
    );
    let state = harness.state();
    assert_eq!(state.chosen, Some(library_ref(CDN_URL)));
    assert!(state.editor.fonts().get(&library_ref(CDN_URL)).is_some());
}

#[test]
fn the_list_builds_only_the_rows_in_view() {
    let (mut fonts, _) = fake(Box::new(|_| None));
    fonts.accept(SourceId::GoogleFonts);
    let harness = window(fonts);
    let rows = harness
        .query_all_by_label_contains(&tr_args("fonts.download_name", &[("family", "")]))
        .count();
    assert!((3..30).contains(&rows), "{rows} rows");
}

#[test]
fn the_command_palette_opens_the_window_and_the_shortcuts_wait() {
    let bootstrap = egui::Context::default();
    let mut app = RicuciApp::new(&bootstrap, StartOptions::default(), None);
    // Not the consent and the fonts of who runs the tests.
    app.fonts_online = fake(Box::new(|_| None)).0;
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1200.0, 800.0))
        .with_max_steps(16)
        .with_context_setup(RicuciApp::install)
        .build_ui_state(|ui, app: &mut RicuciApp| app.show(ui), app);
    harness.run();
    harness.key_press_modifiers(Modifiers::COMMAND, Key::K);
    harness.run();
    harness
        .get_by_label(tr("command.search"))
        .type_text("altri caratteri");
    harness.run();
    harness.get_by_label(tr("command.more_fonts")).click();
    harness.run();
    assert!(harness.state().fonts_online.is_open());
    harness.get_by_label(tr("fonts.title"));

    harness.key_press(Key::D);
    harness.run();
    assert!(!harness.state().density_map_active());
    harness.key_press(Key::Escape);
    harness.run();
    assert!(!harness.state().fonts_online.is_open());
}
