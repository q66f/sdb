use std::borrow::Cow;
use std::fmt::Write as FmtWrite;
use std::io::{self, Write};

const ANSI_BOLD_ON: &str = "\x1b[1m";
const ANSI_BOLD_OFF: &str = "\x1b[22m";
const ANSI_ITALIC_ON: &str = "\x1b[3m";
const ANSI_ITALIC_OFF: &str = "\x1b[23m";
const ANSI_UNDERLINE_ON: &str = "\x1b[4m";
const ANSI_UNDERLINE_OFF: &str = "\x1b[24m";
const ANSI_RESET: &str = "\x1b[0m";

static NAMED_ENTITIES: &[(&str, char)] = &[
    ("AElig", '\u{00C6}'),
    ("AMP", '&'),
    ("Aacute", '\u{00C1}'),
    ("Acirc", '\u{00C2}'),
    ("Agrave", '\u{00C0}'),
    ("Alpha", '\u{0391}'),
    ("Aring", '\u{00C5}'),
    ("Atilde", '\u{00C3}'),
    ("Auml", '\u{00C4}'),
    ("Beta", '\u{0392}'),
    ("COPY", '\u{00A9}'),
    ("Ccedil", '\u{00C7}'),
    ("Chi", '\u{03A7}'),
    ("Dagger", '\u{2021}'),
    ("Delta", '\u{0394}'),
    ("ETH", '\u{00D0}'),
    ("Eacute", '\u{00C9}'),
    ("Ecirc", '\u{00CA}'),
    ("Egrave", '\u{00C8}'),
    ("Epsilon", '\u{0395}'),
    ("Eta", '\u{0397}'),
    ("Euml", '\u{00CB}'),
    ("GT", '>'),
    ("Gamma", '\u{0393}'),
    ("Iacute", '\u{00CD}'),
    ("Icirc", '\u{00CE}'),
    ("Igrave", '\u{00CC}'),
    ("Iota", '\u{0399}'),
    ("Iuml", '\u{00CF}'),
    ("Kappa", '\u{039A}'),
    ("LT", '<'),
    ("Lambda", '\u{039B}'),
    ("Mu", '\u{039C}'),
    ("Ntilde", '\u{00D1}'),
    ("Nu", '\u{039D}'),
    ("OElig", '\u{0152}'),
    ("Oacute", '\u{00D3}'),
    ("Ocirc", '\u{00D4}'),
    ("Ograve", '\u{00D2}'),
    ("Omega", '\u{03A9}'),
    ("Omicron", '\u{039F}'),
    ("Oslash", '\u{00D8}'),
    ("Otilde", '\u{00D5}'),
    ("Ouml", '\u{00D6}'),
    ("Phi", '\u{03A6}'),
    ("Pi", '\u{03A0}'),
    ("Prime", '\u{2033}'),
    ("Psi", '\u{03A8}'),
    ("QUOT", '"'),
    ("REG", '\u{00AE}'),
    ("Rho", '\u{03A1}'),
    ("Scaron", '\u{0160}'),
    ("Sigma", '\u{03A3}'),
    ("THORN", '\u{00DE}'),
    ("Tau", '\u{03A4}'),
    ("Theta", '\u{0398}'),
    ("Uacute", '\u{00DA}'),
    ("Ucirc", '\u{00DB}'),
    ("Ugrave", '\u{00D9}'),
    ("Upsilon", '\u{03A5}'),
    ("Uuml", '\u{00DC}'),
    ("Xi", '\u{039E}'),
    ("Yacute", '\u{00DD}'),
    ("Yuml", '\u{0178}'),
    ("Zeta", '\u{0396}'),
    ("aacute", '\u{00E1}'),
    ("acirc", '\u{00E2}'),
    ("acute", '\u{00B4}'),
    ("aelig", '\u{00E6}'),
    ("agrave", '\u{00E0}'),
    ("alefsym", '\u{2135}'),
    ("alpha", '\u{03B1}'),
    ("amp", '&'),
    ("and", '\u{2227}'),
    ("ang", '\u{2220}'),
    ("apos", '\''),
    ("aring", '\u{00E5}'),
    ("asymp", '\u{2248}'),
    ("atilde", '\u{00E3}'),
    ("auml", '\u{00E4}'),
    ("bdquo", '\u{201E}'),
    ("beta", '\u{03B2}'),
    ("brvbar", '\u{00A6}'),
    ("bull", '\u{2022}'),
    ("cap", '\u{2229}'),
    ("ccedil", '\u{00E7}'),
    ("cedil", '\u{00B8}'),
    ("cent", '\u{00A2}'),
    ("chi", '\u{03C7}'),
    ("circ", '\u{02C6}'),
    ("clubs", '\u{2663}'),
    ("cong", '\u{2245}'),
    ("copy", '\u{00A9}'),
    ("crarr", '\u{21B5}'),
    ("cup", '\u{222A}'),
    ("curren", '\u{00A4}'),
    ("dagger", '\u{2020}'),
    ("darr", '\u{2193}'),
    ("deg", '\u{00B0}'),
    ("delta", '\u{03B4}'),
    ("diams", '\u{2666}'),
    ("divide", '\u{00F7}'),
    ("eacute", '\u{00E9}'),
    ("ecirc", '\u{00EA}'),
    ("egrave", '\u{00E8}'),
    ("empty", '\u{2205}'),
    ("emsp", '\u{2003}'),
    ("ensp", '\u{2002}'),
    ("epsilon", '\u{03B5}'),
    ("equiv", '\u{2261}'),
    ("eta", '\u{03B7}'),
    ("eth", '\u{00F0}'),
    ("euml", '\u{00EB}'),
    ("euro", '\u{20AC}'),
    ("exist", '\u{2203}'),
    ("forall", '\u{2200}'),
    ("frac12", '\u{00BD}'),
    ("frac14", '\u{00BC}'),
    ("frac34", '\u{00BE}'),
    ("frasl", '\u{2044}'),
    ("gamma", '\u{03B3}'),
    ("ge", '\u{2265}'),
    ("gt", '>'),
    ("harr", '\u{2194}'),
    ("hearts", '\u{2665}'),
    ("hellip", '\u{2026}'),
    ("iacute", '\u{00ED}'),
    ("icirc", '\u{00EE}'),
    ("iexcl", '\u{00A1}'),
    ("igrave", '\u{00EC}'),
    ("image", '\u{2111}'),
    ("infin", '\u{221E}'),
    ("int", '\u{222B}'),
    ("iota", '\u{03B9}'),
    ("iquest", '\u{00BF}'),
    ("isin", '\u{2208}'),
    ("iuml", '\u{00EF}'),
    ("kappa", '\u{03BA}'),
    ("lambda", '\u{03BB}'),
    ("lang", '\u{27E8}'),
    ("laquo", '\u{00AB}'),
    ("larr", '\u{2190}'),
    ("lceil", '\u{2308}'),
    ("ldquo", '\u{201C}'),
    ("le", '\u{2264}'),
    ("lfloor", '\u{230A}'),
    ("lowast", '\u{2217}'),
    ("loz", '\u{25CA}'),
    ("lrm", '\u{200E}'),
    ("lsaquo", '\u{2039}'),
    ("lsqb", '['),
    ("lsquo", '\u{2018}'),
    ("lt", '<'),
    ("macr", '\u{00AF}'),
    ("mdash", '\u{2014}'),
    ("micro", '\u{00B5}'),
    ("middot", '\u{00B7}'),
    ("minus", '\u{2212}'),
    ("mu", '\u{03BC}'),
    ("nabla", '\u{2207}'),
    ("nbsp", '\u{00A0}'),
    ("ndash", '\u{2013}'),
    ("ne", '\u{2260}'),
    ("ni", '\u{220B}'),
    ("not", '\u{00AC}'),
    ("notin", '\u{2209}'),
    ("nsub", '\u{2284}'),
    ("ntilde", '\u{00F1}'),
    ("nu", '\u{03BD}'),
    ("oacute", '\u{00F3}'),
    ("ocirc", '\u{00F4}'),
    ("oelig", '\u{0153}'),
    ("ograve", '\u{00F2}'),
    ("oline", '\u{203E}'),
    ("omega", '\u{03C9}'),
    ("omicron", '\u{03BF}'),
    ("oplus", '\u{2295}'),
    ("or", '\u{2228}'),
    ("ordf", '\u{00AA}'),
    ("ordm", '\u{00BA}'),
    ("oslash", '\u{00F8}'),
    ("otilde", '\u{00F5}'),
    ("otimes", '\u{2297}'),
    ("ouml", '\u{00F6}'),
    ("para", '\u{00B6}'),
    ("part", '\u{2202}'),
    ("permil", '\u{2030}'),
    ("perp", '\u{22A5}'),
    ("phi", '\u{03C6}'),
    ("pi", '\u{03C0}'),
    ("piv", '\u{03D6}'),
    ("plusmn", '\u{00B1}'),
    ("pound", '\u{00A3}'),
    ("prime", '\u{2032}'),
    ("prod", '\u{220F}'),
    ("prop", '\u{221D}'),
    ("psi", '\u{03C8}'),
    ("quot", '"'),
    ("radic", '\u{221A}'),
    ("rang", '\u{27E9}'),
    ("raquo", '\u{00BB}'),
    ("rarr", '\u{2192}'),
    ("rceil", '\u{2309}'),
    ("rdquo", '\u{201D}'),
    ("real", '\u{211C}'),
    ("reg", '\u{00AE}'),
    ("rfloor", '\u{230B}'),
    ("rho", '\u{03C1}'),
    ("rlm", '\u{200F}'),
    ("rsaquo", '\u{203A}'),
    ("rsqb", ']'),
    ("rsquo", '\u{2019}'),
    ("sbquo", '\u{201A}'),
    ("scaron", '\u{0161}'),
    ("sdot", '\u{22C5}'),
    ("sect", '\u{00A7}'),
    ("shy", '\u{00AD}'),
    ("sigma", '\u{03C3}'),
    ("sigmaf", '\u{03C2}'),
    ("sim", '\u{223C}'),
    ("spades", '\u{2660}'),
    ("sub", '\u{2282}'),
    ("sube", '\u{2286}'),
    ("sum", '\u{2211}'),
    ("sup", '\u{2283}'),
    ("sup1", '\u{00B9}'),
    ("sup2", '\u{00B2}'),
    ("sup3", '\u{00B3}'),
    ("supe", '\u{2287}'),
    ("szlig", '\u{00DF}'),
    ("tau", '\u{03C4}'),
    ("there4", '\u{2234}'),
    ("theta", '\u{03B8}'),
    ("thetasym", '\u{03D1}'),
    ("thinsp", '\u{2009}'),
    ("thorn", '\u{00FE}'),
    ("tilde", '\u{02DC}'),
    ("times", '\u{00D7}'),
    ("trade", '\u{2122}'),
    ("uacute", '\u{00FA}'),
    ("uarr", '\u{2191}'),
    ("ucirc", '\u{00FB}'),
    ("ugrave", '\u{00F9}'),
    ("uml", '\u{00A8}'),
    ("upsih", '\u{03D2}'),
    ("upsilon", '\u{03C5}'),
    ("uuml", '\u{00FC}'),
    ("weierp", '\u{2118}'),
    ("xi", '\u{03BE}'),
    ("yacute", '\u{00FD}'),
    ("yen", '\u{00A5}'),
    ("yuml", '\u{00FF}'),
    ("zeta", '\u{03B6}'),
    ("zwj", '\u{200D}'),
    ("zwnj", '\u{200C}'),
];

fn is_block_tag(name: &str) -> bool {
    name.eq_ignore_ascii_case("p")
        || name.eq_ignore_ascii_case("div")
        || name.eq_ignore_ascii_case("blockquote")
        || name.eq_ignore_ascii_case("tr")
}

fn is_heading_tag(name: &str) -> bool {
    matches!(name.as_bytes(), [b'h' | b'H', b'1'..=b'6'])
}

fn decode_entity(ent: &str) -> Option<char> {
    if ent.is_empty() {
        return None;
    }

    if let Some(hex) = ent.strip_prefix("#x").or_else(|| ent.strip_prefix("#X")) {
        return u32::from_str_radix(hex, 16)
            .ok()
            .and_then(char::from_u32)
            .filter(|&c| c != '\0');
    }

    if let Some(dec) = ent.strip_prefix('#') {
        return dec
            .parse::<u32>()
            .ok()
            .and_then(char::from_u32)
            .filter(|&c| c != '\0');
    }

    NAMED_ENTITIES
        .binary_search_by(|&(k, _)| k.cmp(ent))
        .ok()
        .map(|idx| NAMED_ENTITIES[idx].1)
}

enum Token<'a> {
    Text(&'a str),
    Char(char),
    StartTag(&'a str),
    EndTag(&'a str),
}

struct HtmlTokenizer<'a> {
    input: &'a str,
    pos: usize,
    skip_tag: &'static str,
}

impl<'a> HtmlTokenizer<'a> {
    fn new(input: &'a str) -> Self {
        Self {
            input,
            pos: 0,
            skip_tag: "",
        }
    }

    fn remaining(&self) -> &'a str {
        &self.input[self.pos..]
    }

    fn consume_comment(&mut self, rem: &'a str) -> bool {
        if !rem.starts_with("<!--") {
            return false;
        }
        if let Some(end) = rem.find("-->") {
            self.pos += end + 3;
        } else {
            self.pos = self.input.len();
        }
        true
    }

    fn consume_tag(&mut self, rem: &'a str) -> Option<Token<'a>> {
        let body = rem.strip_prefix('<')?;
        let name = body.strip_prefix('/').unwrap_or(body);
        if !name.starts_with(|c: char| c.is_ascii_alphabetic() || matches!(c, '!' | '?')) {
            return None;
        }

        let mut in_quote = None;
        let mut tag_len = None;

        for (idx, b) in rem.bytes().enumerate().skip(1) {
            match (b, in_quote) {
                (b'"' | b'\'', None) => in_quote = Some(b),
                (b, Some(q)) if b == q => in_quote = None,
                (b'<', None) => return None,
                (b'>', None) => {
                    tag_len = Some(idx);
                    break;
                }
                _ => {}
            }
        }

        let end = tag_len?;

        let tag_content = rem[1..end].trim();
        self.pos += end + 1;

        let (tag_body, is_close) = match tag_content.strip_prefix('/') {
            Some(rest) => (rest, true),
            None => (tag_content, false),
        };

        let tag_name = tag_body
            .split(|c: char| c.is_whitespace() || c == '/')
            .next()
            .unwrap_or("")
            .trim();

        if !self.skip_tag.is_empty() {
            self.skip_tag = "";
            return None;
        }

        if !is_close
            && (tag_name.eq_ignore_ascii_case("script") || tag_name.eq_ignore_ascii_case("style"))
        {
            self.skip_tag = if tag_name.eq_ignore_ascii_case("script") {
                "script"
            } else {
                "style"
            };
            return None;
        }

        if is_close {
            Some(Token::EndTag(tag_name))
        } else {
            Some(Token::StartTag(tag_name))
        }
    }

    fn consume_entity(&mut self, rem: &'a str) -> Option<Token<'a>> {
        if !rem.starts_with('&') {
            return None;
        }

        let bytes = rem.as_bytes();
        let mut end = None;
        for (i, &b) in bytes.iter().enumerate().skip(1).take(32) {
            if b == b';' {
                end = Some(i);
                break;
            }
            if !b.is_ascii_alphanumeric() && b != b'#' {
                break;
            }
        }

        let semi = end?;
        let entity_name = &rem[1..semi];
        self.pos += semi + 1;
        if let Some(ch) = decode_entity(entity_name) {
            Some(Token::Char(ch))
        } else {
            Some(Token::Text(&rem[..semi + 1]))
        }
    }
}

impl<'a> Iterator for HtmlTokenizer<'a> {
    type Item = Token<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        while self.pos < self.input.len() {
            let rem = self.remaining();

            if !self.skip_tag.is_empty() {
                let Some(next) = rem.find('<') else {
                    self.pos = self.input.len();
                    return None;
                };
                self.pos += next;
                let rem = self.remaining();
                let closes_raw_text = rem.strip_prefix("</").is_some_and(|end| {
                    let name_len = self.skip_tag.len();
                    end.get(..name_len)
                        .is_some_and(|name| name.eq_ignore_ascii_case(self.skip_tag))
                        && end
                            .as_bytes()
                            .get(name_len)
                            .is_some_and(|b| b.is_ascii_whitespace() || matches!(b, b'>' | b'/'))
                });
                let start = self.pos;
                if closes_raw_text {
                    self.consume_tag(rem);
                }
                if self.pos == start {
                    self.pos += 1;
                }
                continue;
            }

            if self.consume_comment(rem) {
                continue;
            }

            let start = self.pos;
            if let Some(token) = self.consume_tag(rem) {
                return Some(token);
            }
            if self.pos != start {
                continue;
            }

            if rem.starts_with('&')
                && let Some(token) = self.consume_entity(rem)
            {
                return Some(token);
            }

            let next_special = rem.find(['<', '&']).unwrap_or(rem.len());
            if next_special > 0 {
                let text = &rem[..next_special];
                self.pos += next_special;
                return Some(Token::Text(text));
            }

            let ch = rem.chars().next()?;
            self.pos += ch.len_utf8();
            return Some(Token::Char(ch));
        }

        None
    }
}

enum ListKind {
    Unordered,
    Ordered(usize),
}

struct TerminalRenderer<'a, W: Write + ?Sized> {
    out: &'a mut W,
    is_tty: bool,
    buffer: String,
    error: Option<io::Error>,
    list_stack: Vec<ListKind>,
    indent: usize,
    newlines: usize,
    last_was_space: bool,
    bold_depth: usize,
    italic_depth: usize,
    underline_depth: usize,
}

impl<'a, W: Write + ?Sized> TerminalRenderer<'a, W> {
    fn new(is_tty: bool, capacity: usize, out: &'a mut W) -> Self {
        Self {
            out,
            is_tty,
            buffer: String::with_capacity(capacity.min(4096)),
            error: None,
            list_stack: Vec::new(),
            indent: 0,
            newlines: 2,
            last_was_space: true,
            bold_depth: 0,
            italic_depth: 0,
            underline_depth: 0,
        }
    }

    fn flush(&mut self) {
        if !self.buffer.is_empty() {
            if self.error.is_none() {
                self.error = self.out.write_all(self.buffer.as_bytes()).err();
            }
            self.buffer.clear();
        }
    }

    fn ensure_newlines(&mut self, count: usize) {
        while self.newlines < count {
            self.buffer.push('\n');
            self.newlines += 1;
        }
        self.last_was_space = true;
    }

    fn push_char(&mut self, c: char) {
        if c.is_ascii_whitespace() {
            if !self.last_was_space {
                self.buffer.push(' ');
                self.last_was_space = true;
            }
            return;
        }

        if self.newlines > 0 {
            for _ in 0..self.indent {
                self.buffer.push(' ');
            }
        }

        self.buffer.push(c);
        self.last_was_space = false;
        self.newlines = 0;

        if self.buffer.len() >= 4000 {
            self.flush();
        }
    }

    fn push_str(&mut self, s: &str) {
        for c in s.chars() {
            self.push_char(c);
        }
    }

    fn push_bold(&mut self) {
        if self.is_tty && self.bold_depth == 0 {
            self.buffer.push_str(ANSI_BOLD_ON);
        }
        self.bold_depth += 1;
    }

    fn pop_bold(&mut self) {
        if self.bold_depth > 0 {
            self.bold_depth -= 1;
            if self.is_tty && self.bold_depth == 0 {
                self.buffer.push_str(ANSI_BOLD_OFF);
            }
        }
    }

    fn push_italic(&mut self) {
        if self.is_tty && self.italic_depth == 0 {
            self.buffer.push_str(ANSI_ITALIC_ON);
        }
        self.italic_depth += 1;
    }

    fn pop_italic(&mut self) {
        if self.italic_depth > 0 {
            self.italic_depth -= 1;
            if self.is_tty && self.italic_depth == 0 {
                self.buffer.push_str(ANSI_ITALIC_OFF);
            }
        }
    }

    fn push_underline(&mut self) {
        if self.is_tty && self.underline_depth == 0 {
            self.buffer.push_str(ANSI_UNDERLINE_ON);
        }
        self.underline_depth += 1;
    }

    fn pop_underline(&mut self) {
        if self.underline_depth > 0 {
            self.underline_depth -= 1;
            if self.is_tty && self.underline_depth == 0 {
                self.buffer.push_str(ANSI_UNDERLINE_OFF);
            }
        }
    }

    fn handle_start_tag(&mut self, name: &str) {
        if name.eq_ignore_ascii_case("b") || name.eq_ignore_ascii_case("strong") {
            self.push_bold();
        } else if name.eq_ignore_ascii_case("i") || name.eq_ignore_ascii_case("em") {
            self.push_italic();
        } else if name.eq_ignore_ascii_case("u") {
            self.push_underline();
        } else if name.eq_ignore_ascii_case("br") {
            self.ensure_newlines(1);
        } else if is_block_tag(name) {
            self.ensure_newlines(2);
        } else if is_heading_tag(name) {
            self.ensure_newlines(2);
            self.push_bold();
        } else if name.eq_ignore_ascii_case("ul") {
            self.ensure_newlines(2);
            self.list_stack.push(ListKind::Unordered);
        } else if name.eq_ignore_ascii_case("ol") {
            self.ensure_newlines(2);
            self.list_stack.push(ListKind::Ordered(0));
        } else if name.eq_ignore_ascii_case("li") {
            self.ensure_newlines(1);
            if !self.list_stack.is_empty() {
                let stack_len = self.list_stack.len();
                let base_indent = (stack_len - 1) * 3;
                for _ in 0..base_indent {
                    self.buffer.push(' ');
                }
                let top = self.list_stack.last_mut().unwrap();
                let marker_len = match top {
                    ListKind::Unordered => {
                        self.buffer.push_str("• ");
                        2
                    }
                    ListKind::Ordered(count) => {
                        *count += 1;
                        let start_len = self.buffer.len();
                        let _ = write!(self.buffer, "{}. ", count);
                        self.buffer[start_len..].chars().count()
                    }
                };
                self.indent = base_indent + marker_len;
                self.newlines = 0;
                self.last_was_space = true;
            }
        }
    }

    fn handle_end_tag(&mut self, name: &str) {
        if name.eq_ignore_ascii_case("b") || name.eq_ignore_ascii_case("strong") {
            self.pop_bold();
        } else if name.eq_ignore_ascii_case("i") || name.eq_ignore_ascii_case("em") {
            self.pop_italic();
        } else if name.eq_ignore_ascii_case("u") {
            self.pop_underline();
        } else if is_heading_tag(name) {
            self.pop_bold();
            self.ensure_newlines(2);
        } else if is_block_tag(name) {
            self.ensure_newlines(2);
        } else if name.eq_ignore_ascii_case("ul") || name.eq_ignore_ascii_case("ol") {
            self.list_stack.pop();
            self.indent = self.list_stack.len() * 3;
            self.ensure_newlines(2);
        }
    }

    fn finish(&mut self) {
        self.ensure_newlines(1);
        if self.is_tty {
            self.buffer.push_str(ANSI_RESET);
        }
        self.flush();
    }
}

pub fn render_html_to<W: Write + ?Sized>(data: &[u8], is_tty: bool, out: &mut W) {
    let _ = try_render_html_to(data, is_tty, out);
}

pub(crate) fn try_render_html_to<W: Write + ?Sized>(
    data: &[u8],
    is_tty: bool,
    out: &mut W,
) -> io::Result<()> {
    let input: Cow<'_, str> = String::from_utf8_lossy(data);
    let mut renderer = TerminalRenderer::new(is_tty, input.len(), out);
    let tokenizer = HtmlTokenizer::new(&input);

    for token in tokenizer {
        match token {
            Token::Text(s) => renderer.push_str(s),
            Token::Char(c) => renderer.push_char(c),
            Token::StartTag(name) => renderer.handle_start_tag(name),
            Token::EndTag(name) => renderer.handle_end_tag(name),
        }
    }

    renderer.finish();
    renderer.error.map_or(Ok(()), Err)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render(html: &str, is_tty: bool) -> String {
        let mut out = Vec::new();
        render_html_to(html.as_bytes(), is_tty, &mut out);
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn test_entity_decoding() {
        let output = render(
            "<p>&amp; &lt; &gt; &quot; &apos; &nbsp; &Eacute; &copy; &#x1F600; &euro;</p>",
            false,
        );
        assert_eq!(output, "& < > \" ' \u{00a0} É © \u{1f600} €\n\n");
    }

    #[test]
    fn test_styles() {
        let output = render("<b>bold</b> <i>italic</i> <u>underline</u>", true);
        assert!(output.contains("\x1b[1mbold\x1b[22m"));
        assert!(output.contains("\x1b[3mitalic\x1b[23m"));
        assert!(output.contains("\x1b[4munderline\x1b[24m"));
    }

    #[test]
    fn test_ordered_list() {
        let output = render("<ol><li>one</li><li>two</li></ol>", false);
        assert!(output.contains("1. one"));
        assert!(output.contains("2. two"));
    }

    #[test]
    fn test_comparison_text_and_markup() {
        let output = render("2 < 3 and 5 > 4, one < two <b>three</b>", false);
        assert_eq!(output, "2 < 3 and 5 > 4, one < two three\n");
    }

    #[test]
    fn test_script_style_skip() {
        let output = render(
            "<script>if (a < b) f()</SCRIPT><p>text</p><style>body{}</style>",
            false,
        );
        assert_eq!(output, "text\n\n");
    }
}
