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
//! [`check_references`] bounds what is left: `use` and the `href` of gradients
//! and patterns.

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
    let mut pending = vec![(xml.root_element(), 0usize, 0usize)];
    while let Some((node, depth, references)) = pending.pop() {
        remaining = remaining.checked_sub(1).ok_or(SvgError::TooMuchWork)?;
        if depth > MAX_ELEMENT_DEPTH || references > MAX_REFERENCE_DEPTH {
            return Err(SvgError::TooMuchWork);
        }
        if references > 0 {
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
    Ok(())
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
        // As `usvg` reads it: the text children, one after the other.
        let css: String = node
            .children()
            .filter(Node::is_text)
            .filter_map(|n| n.text())
            .collect();
        if let (Some(css), Some(end)) = (without_properties(&css), end_tag(self.text, node)) {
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
