//! [`Remarks`] — finds what each comment belongs to.

use rdf_canonical_form::{Comment, CommentPlace, DocumentPlace};
use rdf_structural_model::{BlankNodeId, DocumentPosition, Subject, Triple};

use crate::Error;

/// The comments that have no place yet, and what the parser has seen around
/// them.
pub(crate) struct Remarks {
    limit: usize,
    /// The bytes of all comments here.
    held: usize,
    /// Those that belong to what comes next.
    // bounded: by `limit`, as are the comments in `outer` and `placed`.
    waiting: Vec<Comment>,
    /// Those of each open property element, whose value is not known yet.
    // bounded: one per open element.
    outer: Vec<Vec<Comment>>,
    // bounded: one per open element.
    nodes: Vec<OpenNode>,
    /// The open triple terms. What is in them is not a statement.
    terms: usize,
    last: Last,
    lines: Lines,
    is_started: bool,
    placed: Vec<(DocumentPlace, Comment)>,
}

/// What stands before a comment on its line.
enum Last {
    Nothing,
    /// A property element that is open.
    Property,
    Place(Box<CommentPlace>),
}

struct OpenNode {
    line: u64,
    has_statements: bool,
    /// The statement that has it as its value, if that is known already.
    value: Option<Triple>,
}

/// Where the parser is in the text.
struct Lines {
    line: u64,
    /// The line breaks since the last markup or text.
    breaks: usize,
    /// The white space at the start of the line.
    indent: usize,
    after: Option<After>,
}

/// The last comment, while only white space follows it.
#[derive(Clone, Copy)]
struct After {
    /// It has nothing before it on its line but other comments.
    is_alone: bool,
    is_waiting: bool,
}

impl Lines {
    const BREAKS: [char; 2] = ['\n', '\r'];

    /// Pass markup or the text of a literal with these line breaks.
    const fn pass(&mut self, breaks: u64) {
        self.breaks = 0;
        self.after = None;
        self.line += breaks;
    }

    fn space(&mut self, space: &str) {
        let breaks = space.replace("\r\n", "\n").matches(Self::BREAKS).count();
        self.breaks += breaks;
        self.line += breaks as u64;
        if let Some(last) = space.rfind(Self::BREAKS) {
            self.indent = space.len() - last - 1;
        }
    }

    /// The text of a comment without its marks. A line loses the indentation
    /// that the comment has, and gets that of its new place when it is
    /// written.
    fn text(&self, markup: &str) -> String {
        let text = markup.strip_prefix("<!--").unwrap_or(markup);
        let text = text.strip_suffix("-->").unwrap_or(text);
        // An XML parser reads every line break as this one.
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        let mut lines = text.split('\n');
        let mut result = lines.next().unwrap_or_default().to_owned();
        for line in lines {
            let spaces = line.len() - line.trim_start_matches([' ', '\t']).len();
            result.push('\n');
            result.push_str(&line[spaces.min(self.indent)..]);
        }
        result
    }
}

impl Remarks {
    pub(super) const fn new(limit: usize) -> Self {
        Self {
            limit,
            held: 0,
            waiting: Vec::new(),
            outer: Vec::new(),
            nodes: Vec::new(),
            terms: 0,
            last: Last::Nothing,
            lines: Lines {
                line: 0,
                // The first line has nothing before it.
                breaks: 1,
                indent: 0,
                after: None,
            },
            is_started: false,
            placed: Vec::new(),
        }
    }

    pub(super) fn take(&mut self) -> Vec<(DocumentPlace, Comment)> {
        let placed = std::mem::take(&mut self.placed);
        let bytes: usize = placed.iter().map(|(_, comment)| comment.bytes()).sum();
        self.held -= bytes;
        placed
    }

    pub(super) fn space(&mut self, space: &str) {
        self.lines.space(space);
    }

    /// Markup or the text of a literal comes, other than a comment.
    pub(super) fn before_markup(&mut self) {
        self.detach();
    }

    pub(super) const fn after_markup(&mut self, breaks: u64) {
        self.lines.pass(breaks);
    }

    /// An empty line follows the last comment.
    fn detach(&mut self) {
        if self.lines.breaks > 1
            && self.lines.after.is_some_and(|it| it.is_waiting)
            && let Some(last) = self.waiting.pop()
        {
            let text = last.text().to_owned();
            self.waiting.push(Comment::new(text, last.position(), true));
        }
    }

    pub(super) fn comment(
        &mut self,
        markup: &str,
        position: DocumentPosition,
    ) -> Result<(), Error> {
        self.detach();
        let is_alone = match self.lines.after {
            Some(after) if self.lines.breaks == 0 => after.is_alone,
            _ => self.lines.breaks > 0,
        };
        let comment = Comment::new(self.lines.text(markup), position, false);
        self.lines.pass(markup.matches('\n').count() as u64);
        self.held += comment.bytes();
        if self.held > self.limit {
            return Err(Error::CommentLimit { limit: self.limit });
        }
        let mut is_waiting = false;
        match (&self.last, self.outer.last_mut()) {
            (Last::Property, Some(outer)) if !is_alone => outer.push(comment),
            (_, Some(outer)) if self.terms > 0 => outer.push(comment),
            (Last::Place(place), _) if !is_alone => {
                let place = DocumentPlace::Graph(place.clone());
                self.placed.push((place, comment));
            }
            _ => {
                self.waiting.push(comment);
                is_waiting = true;
            }
        }
        self.lines.after = Some(After {
            is_alone,
            is_waiting,
        });
        Ok(())
    }

    fn place(&mut self, comments: Vec<Comment>, place: &CommentPlace) {
        let place = |comment| (DocumentPlace::Graph(Box::new(place.clone())), comment);
        self.placed.extend(comments.into_iter().map(place));
    }

    fn place_waiting(&mut self, place: &CommentPlace) {
        let waiting = std::mem::take(&mut self.waiting);
        self.place(waiting, place);
    }

    /// The waiting comments are about the value of the open property.
    fn give_to_property(&mut self) {
        if let Some(outer) = self.outer.last_mut() {
            outer.append(&mut self.waiting);
        }
    }

    pub(super) fn root(&mut self) {
        self.is_started = true;
        let waiting = self.waiting.drain(..);
        self.placed
            .extend(waiting.map(|comment| (DocumentPlace::Start, comment)));
    }

    /// The comments after the last subject.
    pub(super) fn finish(&mut self) {
        self.detach();
        let waiting = self.waiting.drain(..);
        self.placed
            .extend(waiting.map(|comment| (DocumentPlace::End, comment)));
    }

    /// A node element starts that is no value.
    pub(super) fn subject(&mut self, subject: &Subject, has_statements: bool) {
        if !std::mem::replace(&mut self.is_started, true) {
            // The document has no root, so only an empty line tells what is
            // about the document.
            let last = self.waiting.iter().rposition(Comment::is_detached);
            let of_document = self.waiting.drain(..last.map_or(0, |last| last + 1));
            self.placed
                .extend(of_document.map(|comment| (DocumentPlace::Start, comment)));
        }
        let place = CommentPlace::Subject(subject.clone());
        self.place_waiting(&place);
        self.last = Last::Place(Box::new(place));
        self.open(has_statements, None);
    }

    /// A node element starts in a property element.
    pub(super) fn nested(&mut self, has_statements: bool) {
        if self.terms == 0 {
            self.give_to_property();
            self.last = Last::Property;
            self.open(has_statements, None);
        }
    }

    /// A node element starts that is the object of `value`.
    pub(super) fn value(&mut self, value: Triple, has_statements: bool) {
        if self.terms == 0 {
            let place = CommentPlace::Value(value.clone());
            self.place_waiting(&place);
            self.last = Last::Place(Box::new(place));
            self.open(has_statements, Some(value));
        }
    }

    /// The open property element is a node as well, the object of `value`.
    pub(super) fn resource(&mut self, value: &Triple) {
        if self.terms == 0 {
            self.waiting = self.outer.pop().unwrap_or_default();
            self.outer.push(Vec::new());
            self.value(value.clone(), false);
        }
    }

    /// The node that is a property element as well has ended.
    pub(super) fn end_resource(&mut self) {
        if self.terms == 0 {
            self.outer.pop();
        }
    }

    fn open(&mut self, has_statements: bool, value: Option<Triple>) {
        let line = self.lines.line;
        self.nodes.push(OpenNode {
            line,
            has_statements,
            value,
        });
    }

    pub(super) fn end_node(&mut self, subject: &Subject) {
        if self.terms > 0 {
            return;
        }
        let Some(node) = self.nodes.pop() else {
            return;
        };
        let end = CommentPlace::End(subject.clone());
        if node.has_statements {
            self.place_waiting(&end);
        }
        let is_long = node.has_statements && node.line < self.lines.line;
        self.last = if let Some(value) = node.value {
            self.place_waiting(&CommentPlace::Value(value.clone()));
            Last::Place(Box::new(CommentPlace::ValueLine(value)))
        } else if self.outer.is_empty() {
            let above = CommentPlace::Subject(subject.clone());
            self.place_waiting(&above);
            Last::Place(Box::new(if is_long { end } else { above }))
        } else {
            self.give_to_property();
            if is_long {
                Last::Place(Box::new(end))
            } else {
                Last::Property
            }
        };
    }

    pub(super) fn property(&mut self) {
        if self.terms == 0 {
            if let Some(node) = self.nodes.last_mut() {
                node.has_statements = true;
            }
            self.outer.push(std::mem::take(&mut self.waiting));
            self.last = Last::Property;
        }
    }

    pub(super) const fn start_term(&mut self) {
        self.terms += 1;
    }

    pub(super) const fn end_term(&mut self) {
        self.terms -= 1;
    }

    /// The property element of `statement` ends, which is a collection if it
    /// has a `last` cell. Without a statement it said nothing.
    pub(super) fn end_property(&mut self, statement: Option<Triple>, last: Option<BlankNodeId>) {
        if self.terms > 0 {
            return;
        }
        let mut comments = self.outer.pop().unwrap_or_default();
        if let Some(cell) = last {
            self.place_waiting(&CommentPlace::End(Subject::BlankNode(cell)));
        }
        comments.append(&mut self.waiting);
        if let Some(statement) = statement {
            self.place(comments, &CommentPlace::Value(statement.clone()));
            self.last = Last::Place(Box::new(CommentPlace::ValueLine(statement)));
        } else {
            self.waiting = comments;
            self.last = Last::Nothing;
        }
    }
}
