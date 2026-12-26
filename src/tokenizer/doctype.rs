//! Finds the end of a document type declaration.

/// Where the scan of a declaration is.
#[derive(Clone, Copy)]
enum Place {
    /// In the head or after the internal subset.
    Outside,
    /// Between the declarations of the internal subset.
    Subset,
    /// In a declaration of the subset.
    Declaration,
    /// In a literal, up to `quote`; `subset` tells whether it is in a
    /// declaration of the subset.
    Quoted {
        quote: u8,
        subset: bool,
    },
    Comment,
    Instruction,
}

/// A scan that goes on where it stopped when the window grows. It only finds
/// the end: what the declaration says is checked when it is read.
#[derive(Clone, Copy)]
pub(super) struct DoctypeScan {
    place: Place,
    /// The bytes that need no second look.
    done: usize,
}

impl DoctypeScan {
    /// A scan of a window that starts with `opening` bytes of markup.
    pub(super) const fn after(opening: usize) -> Self {
        Self {
            place: Place::Outside,
            done: opening,
        }
    }

    /// The offset of the `>` that ends the declaration, if `window` has it.
    pub(super) fn feed(&mut self, window: &[u8]) -> Option<usize> {
        loop {
            let rest = window.get(self.done..)?;
            match self.place {
                Place::Outside => {
                    let at = self.find(rest, |byte| matches!(byte, b'\'' | b'"' | b'[' | b'>'))?;
                    self.place = match rest[at] {
                        b'>' => return Some(self.done + at),
                        b'[' => Place::Subset,
                        quote => Place::Quoted {
                            quote,
                            subset: false,
                        },
                    };
                    self.done += at + 1;
                }
                Place::Subset => {
                    let at = self.find(rest, |byte| matches!(byte, b']' | b'<'))?;
                    self.done += at;
                    let (place, opening) = match &rest[at..] {
                        [b']', ..] => (Place::Outside, 1),
                        [b'<', b'?', ..] => (Place::Instruction, 2),
                        [b'<', b'!', b'-', b'-', ..] => (Place::Comment, 4),
                        [b'<'] | [b'<', b'!'] | [b'<', b'!', b'-'] => return None,
                        _ => (Place::Declaration, 1),
                    };
                    self.place = place;
                    self.done += opening;
                }
                Place::Declaration => {
                    let at = self.find(rest, |byte| matches!(byte, b'\'' | b'"' | b'>'))?;
                    self.place = match rest[at] {
                        b'>' => Place::Subset,
                        quote => Place::Quoted {
                            quote,
                            subset: true,
                        },
                    };
                    self.done += at + 1;
                }
                Place::Quoted { quote, subset } => {
                    let Some(at) = memchr::memchr(quote, rest) else {
                        self.done = window.len();
                        return None;
                    };
                    self.place = if subset {
                        Place::Declaration
                    } else {
                        Place::Outside
                    };
                    self.done += at + 1;
                }
                Place::Comment => self.close(rest, b"-->")?,
                Place::Instruction => self.close(rest, b"?>")?,
            }
        }
    }

    /// The first byte in `rest` that `ends` accepts; without one, `rest` is
    /// done.
    fn find(&mut self, rest: &[u8], ends: impl Fn(u8) -> bool) -> Option<usize> {
        let found = rest.iter().position(|&byte| ends(byte));
        if found.is_none() {
            self.done += rest.len();
        }
        found
    }

    /// Go behind `delimiter`, back into the subset. Without one, only a part
    /// of it at the end of `rest` is looked at again.
    fn close(&mut self, rest: &[u8], delimiter: &[u8]) -> Option<()> {
        let Some(at) = memchr::memmem::find(rest, delimiter) else {
            self.done += rest.len().saturating_sub(delimiter.len() - 1);
            return None;
        };
        self.place = Place::Subset;
        self.done += at + delimiter.len();
        Some(())
    }
}
