//! A small XML tree that writes back exactly what it read.
//!
//! ETS projects contain far more than KnxCraft understands. Everything that is
//! not edited keeps its original text, including white space, attribute order
//! and the byte order mark.

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};

use crate::Error;

const MAX_DEPTH: usize = 200;
const BOM: char = '\u{feff}';

#[derive(Debug, Clone)]
pub(crate) enum Node {
    Element(Element),
    /// Text, white space, comments and declarations, exactly as in the source.
    Raw(String),
}

#[derive(Debug, Clone)]
pub(crate) struct Element {
    pub name: String,
    attributes: Vec<(String, String)>,
    pub children: Vec<Node>,
    /// Source text of the start tag. `None` once the element has been changed.
    raw_start: Option<String>,
    raw_end: Option<String>,
}

impl Element {
    pub fn new(name: &str, attributes: &[(&str, &str)]) -> Self {
        Self {
            name: name.to_owned(),
            attributes: attributes
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect(),
            children: Vec::new(),
            raw_start: None,
            raw_end: None,
        }
    }

    fn from_event(start: &BytesStart, raw: &str) -> Result<Self, Error> {
        let mut attributes = Vec::new();
        for attribute in start.attributes() {
            let attribute = attribute.map_err(|e| Error::Xml(e.to_string()))?;
            let key: &str = attribute.key.as_ref();
            let value = quick_xml::escape::unescape(&attribute.value)
                .map_err(|e| Error::Xml(e.to_string()))?;
            attributes.push((key.to_owned(), value.into_owned()));
        }
        let name = start.name();
        let name: &str = name.as_ref();
        Ok(Self {
            name: name.to_owned(),
            attributes,
            children: Vec::new(),
            raw_start: Some(raw.to_owned()),
            raw_end: None,
        })
    }

    pub fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    pub fn attributes(&self) -> impl Iterator<Item = (&str, &str)> {
        self.attributes
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
    }

    /// Changes an attribute. A new one goes in front of the attribute `before`,
    /// or to the end if there is no such attribute.
    pub fn set_attribute(&mut self, name: &str, value: &str, before: &str) {
        if self.attribute(name) == Some(value) {
            return;
        }
        self.touch();
        if let Some(entry) = self.attributes.iter_mut().find(|(k, _)| k == name) {
            entry.1 = value.to_owned();
            return;
        }
        let position = self
            .attributes
            .iter()
            .position(|(k, _)| k == before)
            .unwrap_or(self.attributes.len());
        self.attributes
            .insert(position, (name.to_owned(), value.to_owned()));
    }

    pub fn remove_attribute(&mut self, name: &str) {
        if self.attribute(name).is_some() {
            self.touch();
            self.attributes.retain(|(k, _)| k != name);
        }
    }

    /// Forgets the source text of the start tag, so that it is written anew.
    fn touch(&mut self) {
        if self.is_self_closing() {
            self.raw_end = None;
        }
        self.raw_start = None;
    }

    fn is_self_closing(&self) -> bool {
        match &self.raw_start {
            Some(raw) => raw.ends_with("/>"),
            None => self.children.is_empty() && self.raw_end.is_none(),
        }
    }

    pub fn elements(&self) -> impl Iterator<Item = &Element> {
        self.children.iter().filter_map(|node| match node {
            Node::Element(element) => Some(element),
            Node::Raw(_) => None,
        })
    }

    pub fn elements_mut(&mut self) -> impl Iterator<Item = &mut Element> {
        self.children.iter_mut().filter_map(|node| match node {
            Node::Element(element) => Some(element),
            Node::Raw(_) => None,
        })
    }

    /// Text directly in this element, without comments.
    pub fn text(&self) -> String {
        let mut text = String::new();
        for node in &self.children {
            let Node::Raw(raw) = node else { continue };
            let cdata = raw.strip_prefix("<![CDATA[");
            if let Some(cdata) = cdata.and_then(|raw| raw.strip_suffix("]]>")) {
                text.push_str(cdata);
            } else if !raw.starts_with('<') {
                match quick_xml::escape::unescape(raw) {
                    Ok(resolved) => text.push_str(&resolved),
                    Err(_) => text.push_str(raw),
                }
            }
        }
        text
    }

    /// Depth-first search through this element and everything below it.
    pub fn any(&self, test: &mut dyn FnMut(&Element) -> bool) -> bool {
        test(self) || self.elements().any(|child| child.any(test))
    }

    /// Adds `child` after the last child element. `depth` is the depth of this
    /// element, with the root at 0.
    pub fn append(&mut self, child: Element, depth: usize, layout: &Layout) {
        if self.is_self_closing() {
            self.touch();
        }
        let last = self
            .children
            .iter()
            .rposition(|node| matches!(node, Node::Element(_)));
        match last {
            Some(index) => {
                self.children.insert(index + 1, Node::Element(child));
                if let Some(space) = layout.line(depth + 1) {
                    self.children.insert(index + 1, Node::Raw(space));
                }
            }
            None => {
                self.children.retain(|node| !is_blank(node));
                self.children.extend(layout.line(depth + 1).map(Node::Raw));
                self.children.push(Node::Element(child));
                self.children.extend(layout.line(depth).map(Node::Raw));
            }
        }
    }

    /// Adds `child` behind the last child element with one of the names, or as
    /// the first child if there is none.
    pub fn insert_after(&mut self, names: &[&str], child: Element, depth: usize, layout: &Layout) {
        if self.elements().next().is_none() {
            return self.append(child, depth, layout);
        }
        let position = self
            .children
            .iter()
            .rposition(|node| matches!(node, Node::Element(e) if names.contains(&e.name.as_str())))
            .map_or(0, |index| index + 1);
        self.children.insert(position, Node::Element(child));
        if let Some(space) = layout.line(depth + 1) {
            self.children.insert(position, Node::Raw(space));
        }
    }

    /// Removes the first child element that passes the test and returns it.
    pub fn remove(&mut self, test: impl Fn(&Element) -> bool) -> Option<Element> {
        let index = self
            .children
            .iter()
            .position(|node| matches!(node, Node::Element(e) if test(e)))?;
        let Node::Element(removed) = self.children.remove(index) else {
            return None;
        };
        if index > 0 && is_blank(&self.children[index - 1]) {
            self.children.remove(index - 1);
        }
        if self.children.iter().all(is_blank) {
            self.children.clear();
            self.raw_start = None;
            self.raw_end = None;
        }
        Some(removed)
    }

    fn write(&self, out: &mut String) {
        let self_closing = self.is_self_closing();
        match &self.raw_start {
            Some(raw) => out.push_str(raw),
            None => {
                out.push('<');
                out.push_str(&self.name);
                for (name, value) in &self.attributes {
                    out.push(' ');
                    out.push_str(name);
                    out.push_str("=\"");
                    escape_attribute(value, out);
                    out.push('"');
                }
                out.push_str(if self_closing { " />" } else { ">" });
            }
        }
        if self_closing {
            return;
        }
        for child in &self.children {
            child.write(out);
        }
        match &self.raw_end {
            Some(raw) => out.push_str(raw),
            None => {
                out.push_str("</");
                out.push_str(&self.name);
                out.push('>');
            }
        }
    }
}

impl Node {
    fn write(&self, out: &mut String) {
        match self {
            Node::Element(element) => element.write(out),
            Node::Raw(raw) => out.push_str(raw),
        }
    }
}

fn is_blank(node: &Node) -> bool {
    matches!(node, Node::Raw(raw) if raw.trim().is_empty())
}

fn escape_attribute(value: &str, out: &mut String) {
    for c in value.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\t' => out.push_str("&#x9;"),
            '\n' => out.push_str("&#xA;"),
            '\r' => out.push_str("&#xD;"),
            _ => out.push(c),
        }
    }
}

/// How new elements are placed on lines, taken from the source document.
#[derive(Debug, Clone, Default)]
pub(crate) struct Layout {
    newline: Option<&'static str>,
}

impl Layout {
    fn detect(source: &str) -> Self {
        // Without a line break behind the root's start tag, nothing is indented.
        let newline = if source.contains(">\r\n") {
            Some("\r\n")
        } else if source.contains(">\n") {
            Some("\n")
        } else {
            None
        };
        Self { newline }
    }

    fn line(&self, depth: usize) -> Option<String> {
        self.newline
            .map(|newline| format!("{newline}{}", "  ".repeat(depth)))
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Document {
    prolog: String,
    pub root: Element,
    epilog: String,
    pub layout: Layout,
}

impl Document {
    /// A new document in the form that ETS uses for the files it exports.
    pub fn new(root: Element) -> Self {
        Self {
            prolog: format!(
                "{BOM}<?xml version=\"1.0\" encoding=\"utf-8\" standalone=\"yes\"?>\r\n"
            ),
            root,
            epilog: String::new(),
            layout: Layout {
                newline: Some("\r\n"),
            },
        }
    }

    pub fn parse(source: &str) -> Result<Self, Error> {
        let bom_length = if source.starts_with(BOM) {
            BOM.len_utf8()
        } else {
            0
        };
        let (bom, body) = source.split_at(bom_length);
        let mut prolog = bom.to_owned();
        let mut epilog = String::new();
        let mut root: Option<Element> = None;
        let mut open: Vec<Element> = Vec::new();
        let mut reader = Reader::from_str(body);
        let mut position = 0;

        loop {
            let event = reader.read_event().map_err(|e| Error::Xml(e.to_string()))?;
            let end = reader.buffer_position() as usize;
            let raw = &body[position..end];
            position = end;

            let complete = match event {
                Event::Eof => break,
                Event::Start(start) => {
                    if open.len() >= MAX_DEPTH {
                        return Err(Error::Xml("elements are nested too deeply".into()));
                    }
                    open.push(Element::from_event(&start, raw)?);
                    continue;
                }
                Event::Empty(start) => Element::from_event(&start, raw)?,
                Event::End(_) => {
                    let mut element = open
                        .pop()
                        .ok_or_else(|| Error::Xml("unexpected end tag".into()))?;
                    element.raw_end = Some(raw.to_owned());
                    element
                }
                _ => {
                    match open.last_mut() {
                        Some(parent) => parent.children.push(Node::Raw(raw.to_owned())),
                        None if root.is_none() => prolog.push_str(raw),
                        None => epilog.push_str(raw),
                    }
                    continue;
                }
            };
            match open.last_mut() {
                Some(parent) => parent.children.push(Node::Element(complete)),
                None if root.is_none() => root = Some(complete),
                None => return Err(Error::Xml("more than one root element".into())),
            }
        }
        if !open.is_empty() {
            return Err(Error::Xml("the document ends inside an element".into()));
        }
        Ok(Self {
            prolog,
            root: root.ok_or_else(|| Error::Xml("no root element".into()))?,
            epilog,
            layout: Layout::detect(body),
        })
    }

    pub fn to_xml(&self) -> String {
        let mut out = self.prolog.clone();
        self.root.write(&mut out);
        out.push_str(&self.epilog);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unchanged_documents_are_written_back_exactly() {
        for source in [
            "\u{feff}<?xml version=\"1.0\"?>\r\n<a>\r\n  <b x='1'  y=\"&#228;&amp;\"/>\r\n</a >\r\n",
            "<a><!-- c --><b></b>t &lt; <![CDATA[<x>]]><c /></a>",
            "<a/>",
        ] {
            assert_eq!(Document::parse(source).unwrap().to_xml(), source);
        }
    }

    #[test]
    fn text_is_resolved() {
        let source = "<a>1 &lt; 2<!-- c --> &amp;&amp; <![CDATA[3 > &lt;]]></a>";
        let doc = Document::parse(source).unwrap();
        assert_eq!(doc.root.text(), "1 < 2 && 3 > &lt;");
    }

    #[test]
    fn only_the_changed_element_is_rewritten() {
        let mut doc = Document::parse("<a><b x='1'/><b x='2'/></a>").unwrap();
        let second = doc.root.elements_mut().nth(1).unwrap();
        second.set_attribute("x", "<\"ä\"\n>", "");
        assert_eq!(
            doc.to_xml(),
            "<a><b x='1'/><b x=\"&lt;&quot;ä&quot;&#xA;&gt;\" /></a>"
        );
    }

    #[test]
    fn removing_what_was_added_restores_the_document() {
        let source = "<a>\n  <b />\n</a>";
        let mut doc = Document::parse(source).unwrap();
        let layout = doc.layout.clone();
        let b = doc.root.elements_mut().next().unwrap();
        b.append(Element::new("c", &[]), 1, &layout);
        assert_eq!(doc.to_xml(), "<a>\n  <b>\n    <c />\n  </b>\n</a>");
        let b = doc.root.elements_mut().next().unwrap();
        b.remove(|e| e.name == "c").unwrap();
        assert_eq!(doc.to_xml(), source);
    }

    #[test]
    fn broken_documents_are_rejected() {
        for source in ["", "<a>", "<a></b>", "<a/><b/>", "<a x='1' x='2'/>"] {
            assert!(Document::parse(source).is_err(), "{source}");
        }
        assert!(Document::parse(&"<a>".repeat(100_000)).is_err());
    }
}
