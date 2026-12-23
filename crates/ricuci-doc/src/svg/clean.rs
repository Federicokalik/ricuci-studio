// SPDX-License-Identifier: AGPL-3.0-or-later

//! What happens to an SVG document before `usvg` converts it.
//!
//! `usvg` expands references without a budget: the content of a marker is
//! copied at each vertex, a pattern for each shape that uses it, and chains of
//! markers, patterns, masks or clip paths recurse on the stack. None of them
//! gives stitches, so [`Cleaned`] rewrites the text of the document:
//! - `marker*`, `mask`, `filter` and `clip-path` go away, as attributes and as
//!   CSS properties; the elements they point to get a name `usvg` skips, so
//!   that a property missed here still finds nothing to expand;
//! - a pattern becomes a gradient with its id and one colour. The real pattern
//!   stays inside, under an id nobody else uses: [`Cleaned::probe`] paints one
//!   small square with each pattern, so `usvg` converts each of them once and
//!   the colour is the one of the full cascade;
//! - a gradient keeps its first and last stop (only the first is sewn).
//!
//! [`check_references`] bounds what is left: `use`, the `href` of gradients
//! and patterns, and the style sheets, whose selectors `usvg` tries on every
//! element.

use super::{MAX_SVG_BYTES, SvgError};
use std::collections::HashMap;
use std::fmt::Write as _;
use std::ops::Range;
use usvg::roxmltree::{Attribute, Document, Node};

/// Most references followed one inside the other.
const MAX_REFERENCE_DEPTH: usize = 16;
/// Most elements nested one inside the other.
const MAX_ELEMENT_DEPTH: usize = 64;
/// Most elements, references expanded.
const MAX_EXPANDED_ELEMENTS: usize = 200_000;
/// Most bytes of attributes copied by references.
const MAX_EXPANDED_BYTES: usize = 2 * MAX_SVG_BYTES;

/// Most bytes of style sheets.
const MAX_CSS_BYTES: usize = 256 * 1024;
/// Most pairs of a selector and an element.
const MAX_CSS_MATCHES: usize = 5_000_000;
/// Most pairs of a declaration and an element.
const MAX_CSS_DECLARATIONS: usize = 20_000_000;
/// Most ancestors looked at for the selectors: `a b c` tries every way to
/// place its parts among the ancestors of an element.
const MAX_CSS_STEPS: usize = 100_000_000;

const XLINK_NS: &str = "http://www.w3.org/1999/xlink";
/// Name of the elements to skip: not an SVG element.
const IGNORED: &str = "ricuci-ignored";
const PROBE: &str = "ricuci-probe";
const REMOVED_PROPERTIES: [&str; 7] = [
    "marker",
    "marker-start",
    "marker-mid",
    "marker-end",
    "mask",
    "filter",
    "clip-path",
];

/// Stops of the gradient that stands for a pattern while probing. The other
/// gradients of a cleaned document have two at most.
pub(super) const PLACEHOLDER_STOPS: usize = 3;

/// The value of `href`, chosen as `usvg` does: the one without namespace first.
fn href<'a>(node: Node<'a, '_>) -> Option<&'a str> {
    let find = |namespace: Option<&str>| {
        node.attributes()
            .find(|a| a.name() == "href" && a.namespace() == namespace)
            .map(|a| a.value())
    };
    find(None).or_else(|| find(Some(XLINK_NS)))
}

/// The id a reference points to: spaces, `#`, the id up to a space, spaces.
fn reference_id(value: &str) -> Option<&str> {
    let value = value
        .trim_matches([' ', '\t', '\n', '\r'])
        .strip_prefix('#')?;
    (!value.is_empty() && !value.contains(' ')).then_some(value)
}

fn is_gradient(node: Node<'_, '_>) -> bool {
    node.has_tag_name("linearGradient") || node.has_tag_name("radialGradient")
}

fn is_paint_server(node: Node<'_, '_>) -> bool {
    is_gradient(node) || node.has_tag_name("pattern")
}

/// Bounds the expansion of the references before `usvg` builds its tree.
pub(super) fn check_references(xml: &Document<'_>) -> Result<(), SvgError> {
    // `usvg` takes the first element with an id for `use`, the last one for
    // paint servers: for these every candidate is followed.
    let mut first = HashMap::new();
    let mut servers: HashMap<&str, Vec<Node<'_, '_>>> = HashMap::new();
    let mut elements = 0usize;
    let mut server_count = 0usize;
    for node in xml.descendants().filter(Node::is_element) {
        elements += 1;
        if let Some(id) = node.attribute("id") {
            first.entry(id).or_insert(node);
        }
        if is_paint_server(node) {
            server_count += 1;
            for id in node.attributes().filter(|a| a.name() == "id") {
                servers.entry(id.value()).or_default().push(node);
            }
        }
    }
    let mut remaining = MAX_EXPANDED_ELEMENTS
        .checked_sub(elements)
        .ok_or(SvgError::TooMuchWork)?;
    let mut bytes = MAX_EXPANDED_BYTES;
    let mut expanded = 0usize;
    let mut deepest = 0usize;
    let mut pending = vec![(xml.root_element(), 0usize, 0usize)];
    while let Some((node, depth, references)) = pending.pop() {
        remaining = remaining.checked_sub(1).ok_or(SvgError::TooMuchWork)?;
        if depth > MAX_ELEMENT_DEPTH || references > MAX_REFERENCE_DEPTH {
            return Err(SvgError::TooMuchWork);
        }
        expanded += 1;
        if references == 0 {
            deepest = deepest.max(depth);
        } else {
            let size = node.attributes().map(|a| a.value().len()).sum();
            bytes = bytes.checked_sub(size).ok_or(SvgError::TooMuchWork)?;
        }
        pending.extend(
            node.children()
                .filter(Node::is_element)
                .map(|n| (n, depth + 1, references)),
        );
        // A reference that cannot be resolved counts as the worst case.
        if node.has_tag_name("use") {
            if let Some(value) = href(node) {
                match reference_id(value).and_then(|id| first.get(id)) {
                    Some(target) => pending.push((*target, depth + 1, references + 1)),
                    None => {
                        remaining = remaining
                            .checked_sub(elements)
                            .ok_or(SvgError::TooMuchWork)?;
                    }
                }
            }
        } else if is_paint_server(node)
            && let Some(value) = href(node)
        {
            match reference_id(value).and_then(|id| servers.get(id)) {
                // The chain is followed in a loop, not nested in the tree.
                Some(targets) => {
                    pending.extend(targets.iter().map(|t| (*t, depth, references + 1)));
                }
                None => {
                    remaining = remaining
                        .checked_sub(server_count)
                        .ok_or(SvgError::TooMuchWork)?;
                }
            }
        }
        if pending.len() > remaining {
            return Err(SvgError::TooMuchWork);
        }
    }
    check_styles(xml, expanded, deepest)
}

/// Bounds the work of the style sheets on `elements` elements, with at most
/// `ancestors` ancestors each.
fn check_styles(xml: &Document<'_>, elements: usize, ancestors: usize) -> Result<(), SvgError> {
    let mut bytes = 0usize;
    let mut cost = CssCost::default();
    for node in xml.descendants().filter(|n| n.has_tag_name("style")) {
        let css = style_text(node);
        bytes += css.len();
        if bytes > MAX_CSS_BYTES {
            return Err(SvgError::TooMuchWork);
        }
        cost.add(&without_comments(&css), ancestors);
    }
    for (count, limit) in [
        (cost.selectors, MAX_CSS_MATCHES),
        (cost.declarations, MAX_CSS_DECLARATIONS),
        (cost.steps, MAX_CSS_STEPS),
    ] {
        if count.saturating_mul(elements) > limit {
            return Err(SvgError::TooMuchWork);
        }
    }
    Ok(())
}

/// Upper bounds for a style sheet without comments. The text is not parsed:
/// where the parser of `usvg` could read it in two ways, the larger one counts.
#[derive(Default)]
struct CssCost {
    selectors: usize,
    declarations: usize,
    steps: usize,
}

impl CssCost {
    fn add(&mut self, css: &str, ancestors: usize) {
        // No selector starts with a digit or a quote: values do.
        let starts_selector = |rest: &str| {
            let mut bytes = rest.trim_start().bytes();
            match bytes.next() {
                Some(b'.') => !bytes.next().is_some_and(|b| b.is_ascii_digit()),
                Some(b) => !b.is_ascii_digit() && !matches!(b, b'"' | b'\'' | b'>' | b'+'),
                None => false,
            }
        };
        let mut descendants = 0usize;
        // The quote of an attribute value: a delimiter inside may be text.
        let mut quote = None;
        let mut previous = b' ';
        let mut start = true;
        for (i, byte) in css.bytes().enumerate() {
            match byte {
                b'{' => {
                    self.selectors += 1;
                    self.declarations += 1;
                }
                b',' if starts_selector(&css[i + 1..]) => self.selectors += 1,
                b';' => self.declarations += 1,
                _ => {}
            }
            match byte {
                b'{' | b'}' | b',' | b';' if quote.is_none() => {
                    self.steps = self
                        .steps
                        .saturating_add(placements(descendants, ancestors));
                    descendants = 0;
                    start = true;
                }
                b if b.is_ascii_whitespace() => {
                    // The first space of a run, between two parts.
                    let run = css.as_bytes()[i - usize::from(i > 0)].is_ascii_whitespace();
                    if !start
                        && (!run || i == 0)
                        && !matches!(previous, b'>' | b'+')
                        && starts_selector(&css[i..])
                    {
                        descendants += 1;
                    }
                }
                b => {
                    if quote == Some(b) {
                        quote = None;
                    } else if quote.is_none() && previous == b'=' && matches!(b, b'"' | b'\'') {
                        quote = Some(b);
                    }
                    previous = b;
                    start = false;
                }
            }
        }
        self.steps = self
            .steps
            .saturating_add(placements(descendants, ancestors));
    }
}

/// Ways to place up to `parts` parts, in order, among `ancestors` ancestors.
fn placements(parts: usize, ancestors: usize) -> usize {
    let mut total = 1usize;
    let mut ways = 1u128;
    for i in 0..parts.min(ancestors) {
        ways = ways * (ancestors - i) as u128 / (i as u128 + 1);
        total = total.saturating_add(usize::try_from(ways).unwrap_or(usize::MAX));
    }
    total
}

/// The text of a style element as `usvg` reads it: its text children, one
/// after the other.
fn style_text(node: Node<'_, '_>) -> String {
    node.children()
        .filter(Node::is_text)
        .filter_map(|n| n.text())
        .collect()
}

/// `css` with a space for each comment: what is counted is what is parsed.
fn without_comments(css: &str) -> String {
    let mut result = String::with_capacity(css.len());
    let mut rest = css;
    while let Some((before, comment)) = rest.split_once("/*") {
        result.push_str(before);
        result.push(' ');
        rest = comment.split_once("*/").map_or("", |(_, after)| after);
    }
    result.push_str(rest);
    result
}

/// The last part of a selector, `tag.class#id`: enough to tell which elements
/// have a marker.
struct LastPart {
    tag: String,
    classes: Vec<String>,
    id: Option<String>,
}

impl LastPart {
    fn new(selector: &str) -> Option<Self> {
        let last = selector
            .trim()
            .rsplit(|c: char| c.is_ascii_whitespace() || matches!(c, '>' | '+'))
            .next()
            .filter(|last| !last.is_empty())?;
        let last = last.split(['[', ':']).next().unwrap_or_default();
        let name_end = last.find(['.', '#']).unwrap_or(last.len());
        let mut part = Self {
            tag: last[..name_end].to_owned(),
            classes: Vec::new(),
            id: None,
        };
        let mut rest = &last[name_end..];
        while let Some(kind) = rest.chars().next() {
            let end = rest[1..].find(['.', '#']).map_or(rest.len(), |at| at + 1);
            let name = rest[1..end].to_owned();
            if kind == '#' {
                part.id = Some(name);
            } else {
                part.classes.push(name);
            }
            rest = &rest[end..];
        }
        Some(part)
    }

    fn matches(&self, node: Node<'_, '_>) -> bool {
        (self.tag.is_empty() || self.tag == "*" || self.tag == node.tag_name().name())
            && self
                .id
                .as_deref()
                .is_none_or(|id| node.attribute("id") == Some(id))
            && self.classes.iter().all(|class| {
                node.attribute("class")
                    .is_some_and(|list| list.split_ascii_whitespace().any(|c| c == class))
            })
    }
}

fn has_marker(declarations: &str) -> bool {
    declarations.split(';').any(|declaration| {
        declaration.split_once(':').is_some_and(|(name, value)| {
            let name = name.trim();
            name.starts_with("marker")
                && REMOVED_PROPERTIES.contains(&name)
                && value.contains("url(")
        })
    })
}

/// Number of elements that name a marker, in an attribute, in `style` or in a
/// style sheet, when the document has markers. Those inside a marker do not
/// count.
pub(super) fn count_markers(xml: &Document<'_>) -> usize {
    if !xml.descendants().any(|n| n.has_tag_name("marker")) {
        return 0;
    }
    let mut parts = Vec::new();
    for node in xml.descendants().filter(|n| n.has_tag_name("style")) {
        for rule in without_comments(&style_text(node)).split('}') {
            if let Some((selectors, declarations)) = rule.rsplit_once('{')
                && has_marker(declarations)
            {
                parts.extend(selectors.split(',').filter_map(LastPart::new));
            }
        }
    }
    xml.descendants()
        .filter(Node::is_element)
        .filter(|node| {
            node.attributes().any(|a| {
                if a.name() == "style" {
                    has_marker(&without_comments(a.value()))
                } else {
                    a.name().starts_with("marker-")
                        && REMOVED_PROPERTIES.contains(&a.name())
                        && a.value().contains("url(")
                }
            }) || parts.iter().any(|part| part.matches(*node))
        })
        .filter(|node| !node.ancestors().any(|n| n.has_tag_name("marker")))
        .count()
}

/// A replacement in the text of the document.
struct Edit {
    range: Range<usize>,
    text: String,
}

struct Pattern {
    /// Where its gradient starts, in the text.
    start: usize,
    /// The start tag of the gradient, without the stops.
    gradient: String,
    /// Prefix of the element, with its colon.
    prefix: String,
}

/// The edits that clean a document.
pub(super) struct Cleaned<'a> {
    text: &'a str,
    edits: Vec<Edit>,
    patterns: Vec<Pattern>,
    probe_prefix: String,
    /// Where the probes go, and the prefix of the root element.
    root: (usize, String),
}

impl<'a> Cleaned<'a> {
    pub(super) fn new(text: &'a str, xml: &Document<'_>) -> Self {
        let root = xml.root_element();
        let mut cleaned = Self {
            text,
            edits: Vec::new(),
            patterns: Vec::new(),
            probe_prefix: probe_prefix(xml),
            root: (
                end_tag(text, root).unwrap_or(root.range().end),
                prefix(text, root).to_owned(),
            ),
        };
        let mut numbers = HashMap::new();
        let mut last = HashMap::new();
        for node in xml.descendants().filter(|n| n.has_tag_name("pattern")) {
            if node.attributes().any(|a| a.name() == "id") {
                for id in node.attributes().filter(|a| a.name() == "id") {
                    last.insert(id.value(), node);
                }
                numbers.insert(node.id(), numbers.len());
            }
        }
        for node in xml.descendants().filter(Node::is_element) {
            for attribute in node.attributes() {
                if REMOVED_PROPERTIES.contains(&attribute.name()) {
                    cleaned.edit(attribute.range(), String::new());
                } else if attribute.name() == "style"
                    && let Some(css) = without_properties(attribute.value())
                {
                    cleaned.edit(attribute.range_value(), escaped(&css));
                }
            }
            match node.tag_name().name() {
                // `tref` copies a text, and texts are not imported.
                "marker" | "mask" | "filter" | "clipPath" | "tref" => cleaned.ignore(node),
                "linearGradient" | "radialGradient" => {
                    let stops: Vec<_> =
                        node.children().filter(|n| n.has_tag_name("stop")).collect();
                    if stops.len() > 2 {
                        for stop in &stops[1..stops.len() - 1] {
                            cleaned.ignore(*stop);
                        }
                    }
                }
                "style" => cleaned.style(node),
                "pattern" => {
                    if let Some(number) = numbers.get(&node.id()) {
                        let next = template(node, &last).and_then(|n| numbers.get(&n.id()));
                        cleaned.pattern(node, *number, next.copied(), &last);
                    }
                }
                _ => {}
            }
        }
        cleaned
    }

    /// Nothing to change: the document can be used as it is.
    pub(super) fn is_unchanged(&self) -> bool {
        self.edits.is_empty() && self.patterns.is_empty()
    }

    pub(super) fn has_patterns(&self) -> bool {
        !self.patterns.is_empty()
    }

    /// The document with one square for each pattern, painted with it: the
    /// names of the squares are read by [`Cleaned::probe_number`].
    pub(super) fn probe(&self) -> String {
        let mut squares = String::new();
        let (end, prefix) = &self.root;
        for number in 0..self.patterns.len() {
            let name = &self.probe_prefix;
            // Writing to a `String` cannot fail.
            let _ = write!(
                squares,
                r#"<{prefix}rect id="{name}-square-{number}" width="1" height="1" style="fill:url(#{name}-{number}) !important;display:inline;visibility:visible"/>"#
            );
        }
        self.write(
            |_, prefix| {
                ["0", "0.5", "1"]
                    .map(|offset| format!(r#"<{prefix}stop offset="{offset}"/>"#))
                    .concat()
            },
            Some((*end, squares)),
        )
    }

    /// The number of the pattern of a square of [`Cleaned::probe`].
    pub(super) fn probe_number(&self, id: &str) -> Option<usize> {
        id.strip_prefix(&self.probe_prefix)?
            .strip_prefix("-square-")?
            .parse()
            .ok()
            .filter(|n| *n < self.patterns.len())
    }

    /// The document to import; `colours` has the colour of each pattern,
    /// `0xRRGGBB`, `None` for one that paints nothing.
    pub(super) fn document(&self, colours: &[Option<u32>]) -> String {
        self.write(
            |number, prefix| {
                colours.get(number).copied().flatten().map_or_else(String::new, |rgb| {
                    ["0", "1"]
                        .map(|offset| {
                            format!(
                                r#"<{prefix}stop offset="{offset}" style="stop-color:#{rgb:06x} !important"/>"#
                            )
                        })
                        .concat()
                })
            },
            None,
        )
    }

    fn write(
        &self,
        stops: impl Fn(usize, &str) -> String,
        last: Option<(usize, String)>,
    ) -> String {
        // (start, end, text), in document order for the same start.
        let mut edits: Vec<(usize, usize, &str)> = Vec::new();
        let gradients: Vec<_> = self
            .patterns
            .iter()
            .enumerate()
            .map(|(i, p)| (p.start, format!("{}{}", p.gradient, stops(i, &p.prefix))))
            .collect();
        edits.extend(
            self.edits
                .iter()
                .map(|e| (e.range.start, e.range.end, e.text.as_str())),
        );
        // After the end of an element that closes at the same place.
        edits.extend(gradients.iter().map(|(at, text)| (*at, *at, text.as_str())));
        if let Some((at, text)) = &last {
            edits.push((*at, *at, text));
        }
        edits.sort_by_key(|e| e.0);
        let mut result = String::with_capacity(self.text.len());
        let mut done = 0;
        for (start, end, text) in edits {
            result.push_str(self.text.get(done..start).unwrap_or_default());
            result.push_str(text);
            done = done.max(end);
        }
        result.push_str(self.text.get(done..).unwrap_or_default());
        result
    }

    fn edit(&mut self, range: Range<usize>, text: String) {
        self.edits.push(Edit { range, text });
    }

    /// Gives `node` a name that `usvg` skips. Its content stays: a `use`
    /// elsewhere may point to it.
    fn ignore(&mut self, node: Node<'_, '_>) {
        let local = local_name(self.text, node);
        let length = local.len();
        self.edit(local, IGNORED.to_owned());
        if let Some(end) = end_tag(self.text, node) {
            let start = end + "</".len() + prefix(self.text, node).len();
            self.edit(start..start + length, IGNORED.to_owned());
        }
    }

    fn style(&mut self, node: Node<'_, '_>) {
        let text = style_text(node);
        let css = without_comments(&text);
        let css = without_properties(&css).or_else(|| (css != text).then_some(css));
        if let (Some(css), Some(end)) = (css, end_tag(self.text, node)) {
            let start = start_tag_end(self.text, node);
            self.edit(start..end, escaped(&css));
        }
    }

    fn pattern(
        &mut self,
        node: Node<'_, '_>,
        number: usize,
        next: Option<usize>,
        ids: &HashMap<&str, Node<'_, '_>>,
    ) {
        let text = self.text;
        let range = node.range();
        let local = local_name(text, node);
        let tag_end = start_tag_end(text, node);
        // The gradient: the start tag of the pattern with only its namespaces,
        // ids and classes, so that references and selectors still find it.
        let mut gradient = String::new();
        gradient.push_str(&text[range.start..local.start]);
        gradient.push_str("linearGradient");
        let _ = write!(gradient, r#" gradientUnits="{}""#, units(node, ids));
        let mut done = local.end;
        for attribute in node
            .attributes()
            .filter(|a| !matches!(a.name(), "id" | "class"))
        {
            gradient.push_str(&text[done..attribute.range().start]);
            done = attribute.range().end;
        }
        let rest = &text[done..tag_end];
        let rest = rest.strip_suffix('>').unwrap_or(rest);
        gradient.push_str(rest.strip_suffix('/').unwrap_or(rest));
        gradient.push('>');
        self.patterns.push(Pattern {
            start: range.start,
            gradient,
            prefix: prefix(text, node).to_owned(),
        });
        // The pattern itself, reachable only by the probe.
        let mut own = format!(r#" id="{}-{number}""#, self.probe_prefix);
        if let Some(next) = next {
            let _ = write!(own, r##" href="#{}-{next}""##, self.probe_prefix);
        }
        self.edit(local.end..local.end, own);
        for attribute in node
            .attributes()
            .filter(|a| matches!(a.name(), "id" | "href"))
        {
            self.edit(attribute.range(), String::new());
        }
        self.edit(
            range.end..range.end,
            format!("</{}linearGradient>", prefix(text, node)),
        );
    }
}

/// The pattern `node` takes its missing attributes and content from.
fn template<'a, 'i>(node: Node<'a, 'i>, ids: &HashMap<&str, Node<'a, 'i>>) -> Option<Node<'a, 'i>> {
    ids.get(reference_id(href(node)?)?).copied()
}

/// `objectBoundingBox` when the pattern depends on the box of the shape: then
/// it does not paint shapes without a box, and neither must the gradient.
fn units(node: Node<'_, '_>, ids: &HashMap<&str, Node<'_, '_>>) -> &'static str {
    let resolve = |name: &str, default: bool| {
        let mut current = Some(node);
        for _ in 0..=MAX_REFERENCE_DEPTH {
            let Some(pattern) = current else { break };
            match pattern.attribute(name) {
                Some("objectBoundingBox") => return true,
                Some("userSpaceOnUse") => return false,
                _ => current = template(pattern, ids),
            }
        }
        default
    };
    if resolve("patternUnits", true) || resolve("patternContentUnits", false) {
        "objectBoundingBox"
    } else {
        "userSpaceOnUse"
    }
}

/// An id prefix that no attribute and no style sheet of the document contains.
fn probe_prefix(xml: &Document<'_>) -> String {
    let mut longest = None;
    let mut look = |text: &str| {
        for (at, found) in text.match_indices(PROBE) {
            let run = text[at + found.len()..]
                .bytes()
                .take_while(|b| *b == b'x')
                .count();
            longest = longest.max(Some(run));
        }
    };
    for node in xml.descendants() {
        node.attributes()
            .for_each(|a: Attribute<'_, '_>| look(a.value()));
        if node.is_text() {
            look(node.text().unwrap_or_default());
        }
    }
    format!("{PROBE}{}", "x".repeat(longest.map_or(0, |run| run + 1)))
}

/// Range of the local name in the start tag of `node`.
fn local_name(text: &str, node: Node<'_, '_>) -> Range<usize> {
    let start = node.range().start + 1 + prefix(text, node).len();
    start..start + node.tag_name().name().len()
}

/// The namespace prefix of the tag of `node`, with its colon; may be empty.
fn prefix<'a>(text: &'a str, node: Node<'_, '_>) -> &'a str {
    let tag = &text[node.range().start + 1..];
    let end = tag
        .find(|c: char| c.is_ascii_whitespace() || matches!(c, '/' | '>'))
        .unwrap_or(tag.len());
    tag[..end].find(':').map_or("", |colon| &tag[..=colon])
}

/// Where the start tag of `node` ends, after its `>`.
fn start_tag_end(text: &str, node: Node<'_, '_>) -> usize {
    let range = node.range();
    let mut quote = None;
    for (i, byte) in text[range.clone()].bytes().enumerate() {
        match (quote, byte) {
            (None, b'"' | b'\'') => quote = Some(byte),
            (None, b'>') => return range.start + i + 1,
            (Some(q), b) if q == b => quote = None,
            _ => {}
        }
    }
    range.end
}

/// Where the end tag of `node` starts; `None` for an empty-element tag.
fn end_tag(text: &str, node: Node<'_, '_>) -> Option<usize> {
    let range = node.range();
    let element = &text[range.clone()];
    if element.ends_with("/>") {
        return None;
    }
    element.rfind("</").map(|at| range.start + at)
}

fn escaped(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => result.push_str("&amp;"),
            '<' => result.push_str("&lt;"),
            '>' => result.push_str("&gt;"),
            '"' => result.push_str("&quot;"),
            '\'' => result.push_str("&apos;"),
            '\r' => result.push_str("&#13;"),
            _ => result.push(c),
        }
    }
    result
}

/// `css` with the names of [`REMOVED_PROPERTIES`] changed to unknown ones;
/// `None` when there is none.
fn without_properties(css: &str) -> Option<String> {
    let is_name = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_') || b >= 0x80;
    let bytes = css.as_bytes();
    let mut result = String::new();
    let mut done = 0;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i..].starts_with(b"/*") {
            // The rest of a comment left open is not read by anybody.
            let Some(length) = css[i + 2..].find("*/") else {
                break;
            };
            i += length + 4;
        } else if is_name(bytes[i]) {
            let start = i;
            while i < bytes.len() && is_name(bytes[i]) {
                i += 1;
            }
            let selector = start > 0 && matches!(bytes[start - 1], b'.' | b'#');
            if !selector
                && REMOVED_PROPERTIES.contains(&&css[start..i])
                && skip_blank(css, i).is_some_and(|at| bytes.get(at) == Some(&b':'))
            {
                result.push_str(&css[done..start]);
                result.push_str("x-");
                done = start;
            }
        } else {
            i += 1;
        }
    }
    (done > 0 || !result.is_empty()).then(|| {
        result.push_str(&css[done..]);
        result
    })
}

/// The first position from `i` after spaces and comments; `None` when a
/// comment is left open.
fn skip_blank(css: &str, mut i: usize) -> Option<usize> {
    loop {
        let rest = &css[i..];
        if let Some(comment) = rest.strip_prefix("/*") {
            i += comment.find("*/")? + 4;
        } else if rest.starts_with(|c: char| c.is_ascii_whitespace()) {
            i += 1;
        } else {
            return Some(i);
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn css_properties_are_renamed_and_nothing_else() {
        for (css, expected) in [
            ("marker:url(#a)", Some("x-marker:url(#a)")),
            (
                "fill:red; clip-path /* c */ : url(#a);stroke:blue",
                Some("fill:red; x-clip-path /* c */ : url(#a);stroke:blue"),
            ),
            (
                ".mask:hover{mask:none;marker-mid:url(#é)}",
                Some(".mask:hover{x-mask:none;x-marker-mid:url(#é)}"),
            ),
            (".mask{fill:red}", None),
            ("mask-type:alpha;x-filter:a", None),
            ("/* mask:none */ fill:red", None),
            ("mask/*", None),
        ] {
            assert_eq!(without_properties(css).as_deref(), expected, "{css}");
        }
    }

    #[test]
    fn the_cost_of_style_sheets_is_never_underestimated() {
        for (css, selectors, declarations, steps) in [
            (".a{fill:#fff;stroke:rgb(1, 2, 3)}", 1, 2, 6),
            (".a, b{fill:red}", 2, 1, 4),
            ("a b  c{x:y}", 1, 1, 1 + 4 + 6 + 2),
            ("a > b + c>d{x:y}", 1, 1, 3),
            // Whether the brace is text or not, the parts add up.
            ("a[x=\"{\"] b c{x:y}", 2, 2, 1 + 4 + 6 + 2),
        ] {
            let mut cost = CssCost::default();
            cost.add(css, 4);
            assert_eq!(
                (cost.selectors, cost.declarations, cost.steps),
                (selectors, declarations, steps),
                "{css}"
            );
        }
        assert_eq!(placements(3, 64), 1 + 64 + 2016 + 41_664);
        assert_eq!(placements(100, 64), usize::MAX);
        assert_eq!(without_comments("a/*{*/b /* c"), "a b  ");
    }

    #[test]
    fn hrefs_are_resolved_as_usvg_does() {
        for (attributes, expected) in [
            (r##"x:href="#a" href="#b""##, Some("b")),
            (r##"href="#b" x:href="#a""##, Some("b")),
            (r##"x:href="  #a ""##, Some("a")),
            (r##"href="file.svg#a""##, None),
            (r##"href="#a b""##, None),
            (r##"href="#""##, None),
        ] {
            let text = format!(r#"<use xmlns:x="{XLINK_NS}" {attributes}/>"#);
            let xml = Document::parse(&text).unwrap();
            assert_eq!(
                href(xml.root_element()).and_then(reference_id),
                expected,
                "{attributes}"
            );
        }
    }

    #[test]
    fn cleaned_documents_stay_well_formed() {
        // A prefix declared on the pattern, nested and adjacent patterns, an
        // id written with an entity, a name that collides with the probes.
        let text = r##"<s:svg xmlns:s="http://www.w3.org/2000/svg" id="ricuci-probex"><s:style><![CDATA[a>b{mask:none}]]></s:style><s:marker id="m"><s:g/></s:marker><q:pattern xmlns:q="http://www.w3.org/2000/svg" id="&#97;" width="1"><s:pattern id='b' href="#a"/></q:pattern><s:pattern id="c"/><s:g style="mask:url('#m');fill:red" filter = 'url(#x)'/></s:svg>"##;
        let xml = Document::parse(text).unwrap();
        let cleaned = Cleaned::new(text, &xml);
        assert_eq!(cleaned.probe_prefix, "ricuci-probexx");
        assert_eq!(cleaned.patterns.len(), 3);
        for output in [
            cleaned.probe(),
            cleaned.document(&[Some(0x00FF_0000), None, Some(1)]),
        ] {
            let xml = Document::parse(&output).unwrap();
            for name in ["marker", "mask", "filter"] {
                assert!(!xml.descendants().any(|n| n.has_tag_name(name)));
                assert!(!xml.descendants().any(|n| n.has_attribute(name)));
            }
            for id in ["a", "b", "c"] {
                let found: Vec<_> = xml
                    .descendants()
                    .filter(|n| n.attribute("id") == Some(id))
                    .collect();
                assert_eq!(found.len(), 1, "{id}: {output}");
                assert!(found[0].has_tag_name("linearGradient"));
            }
        }
    }
}
