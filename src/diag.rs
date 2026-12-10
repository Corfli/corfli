// Source files, spans and Rust-style error messages.


#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Span {
    pub file: u32,
    pub lo: u32,
    pub hi: u32,
}

impl Span {
    pub fn new(file: u32, lo: usize, hi: usize) -> Span {
        Span { file, lo: lo as u32, hi: hi as u32 }
    }
    pub fn to(self, other: Span) -> Span {
        Span { file: self.file, lo: self.lo.min(other.lo), hi: self.hi.max(other.hi) }
    }
}

pub struct SourceFile {
    /// Path as shown to the user (relative to the project root when possible).
    pub display: String,
    pub text: String,
    line_starts: Vec<usize>,
    /// The folder the file is in ("" for text that isn't a file): where
    /// `embed_file` looks.
    pub dir: String,
}

impl SourceFile {
    pub fn new(display: String, text: String) -> SourceFile {
        let mut line_starts = vec![0];
        for (i, b) in text.bytes().enumerate() {
            if b == b'\n' {
                line_starts.push(i + 1);
            }
        }
        SourceFile { display, text, line_starts, dir: String::new() }
    }

    /// 1-based line and column (column counted in characters).
    pub fn line_col(&self, off: usize) -> (usize, usize) {
        let off = off.min(self.text.len());
        let line = match self.line_starts.binary_search(&off) {
            Ok(i) => i,
            Err(i) => i - 1,
        };
        let start = self.line_starts[line];
        let col = self.text[start..off].chars().count() + 1;
        (line + 1, col)
    }

    pub fn line_start(&self, line: usize) -> usize {
        self.line_starts[line - 1]
    }

    pub fn line_text(&self, line: usize) -> &str {
        let start = self.line_starts[line - 1];
        let end = self.line_starts.get(line).copied().unwrap_or(self.text.len());
        self.text[start..end].trim_end_matches(['\n', '\r'])
    }
}

#[derive(Clone, Debug)]
pub struct Diag {
    pub msg: String,
    pub span: Option<Span>,
    pub label: String,
    pub notes: Vec<String>,
}

impl Diag {
    pub fn new(span: Span, msg: impl Into<String>) -> Diag {
        Diag { msg: msg.into(), span: Some(span), label: String::new(), notes: vec![] }
    }
    pub fn plain(msg: impl Into<String>) -> Diag {
        Diag { msg: msg.into(), span: None, label: String::new(), notes: vec![] }
    }
    pub fn label(mut self, l: impl Into<String>) -> Diag {
        self.label = l.into();
        self
    }
    pub fn note(mut self, n: impl Into<String>) -> Diag {
        self.notes.push(n.into());
        self
    }
}

pub struct Style {
    pub color: bool,
}

impl Style {
    pub fn paint(&self, code: &str, s: &str) -> String {
        if self.color {
            format!("\x1b[{}m{}\x1b[0m", code, s)
        } else {
            s.to_string()
        }
    }
}

fn width(s: &str) -> usize {
    s.chars().map(|c| if c == '\t' { 4 } else { 1 }).sum()
}

pub fn render(d: &Diag, files: &[SourceFile], st: &Style) -> String {
    let mut out = String::new();
    out.push_str(&st.paint("1;31", "error"));
    out.push_str(&st.paint("1", &format!(": {}", d.msg)));
    out.push('\n');
    if let Some(sp) = d.span {
        if let Some(f) = files.get(sp.file as usize) {
            let (line, col) = f.line_col(sp.lo as usize);
            let num = line.to_string();
            let pad = " ".repeat(num.len());
            out.push_str(&format!("{}{} {}:{}:{}\n", pad, st.paint("1;34", "-->"), f.display, line, col));
            out.push_str(&format!("{} {}\n", pad, st.paint("1;34", "|")));
            let raw = f.line_text(line);
            out.push_str(&format!("{} {} {}\n", st.paint("1;34", &num), st.paint("1;34", "|"), raw.replace('\t', "    ")));
            let ls = f.line_start(line);
            let lo = sp.lo as usize;
            let hi = (sp.hi as usize).min(ls + raw.len()).max(lo);
            let caret_col = width(&f.text[ls..lo]);
            let w = width(&f.text[lo..hi]).max(1);
            let mut l = format!("{} {} {}{}", pad, st.paint("1;34", "|"), " ".repeat(caret_col), st.paint("1;31", &"^".repeat(w)));
            if !d.label.is_empty() {
                l.push(' ');
                l.push_str(&st.paint("1;31", &d.label));
            }
            out.push_str(&l);
            out.push('\n');
        }
    }
    for n in &d.notes {
        out.push_str(&format!("   {} {}\n", st.paint("1;34", "="), n));
    }
    out
}
