//! Bounded read-only KiCad S-expression reader. Never used for writing designs.
use anyhow::{Result, bail, ensure};

#[derive(Debug)]
pub enum Node {
    Atom(String),
    List(Vec<Node>),
}
impl Node {
    pub fn list(&self) -> &[Node] {
        match self {
            Self::List(v) => v,
            _ => &[],
        }
    }
    pub fn atom(&self) -> &str {
        match self {
            Self::Atom(s) => s,
            _ => "",
        }
    }
    pub fn at(&self, i: usize) -> &str {
        self.list().get(i).map_or("", Self::atom)
    }
    pub fn name(&self) -> &str {
        self.at(0)
    }
    pub fn all<'a>(&'a self, key: &'a str) -> impl Iterator<Item = &'a Node> {
        self.list().iter().filter(move |x| x.name() == key)
    }
    pub fn get(&self, key: &str) -> Option<&Node> {
        self.list().iter().find(|x| x.name() == key)
    }
    pub fn val(&self, key: &str) -> &str {
        self.get(key).map_or("", |n| n.at(1))
    }
    pub fn point(&self, key: &str) -> Result<Option<[i64; 2]>> {
        self.get(key)
            .map(|p| Ok([nm(p.at(1))?, nm(p.at(2))?]))
            .transpose()
    }
    pub fn walk(&self, f: &mut impl FnMut(&Node)) {
        if let Node::List(v) = self {
            f(self);
            for n in v {
                n.walk(f)
            }
        }
    }
}

pub fn parse(input: &str) -> Result<Node> {
    ensure!(input.len() <= 64 << 20, "parse_error: file exceeds 64 MiB");
    let mut stack: Vec<Vec<Node>> = vec![vec![]];
    let mut chars = input.trim_start_matches('\u{feff}').chars().peekable();
    let mut count = 0;
    while let Some(c) = chars.next() {
        if c.is_whitespace() {
            continue;
        }
        count += 1;
        ensure!(
            count <= 4_000_000 && stack.len() <= 128,
            "parse_error: syntax limits exceeded"
        );
        let node = match c {
            '(' => {
                stack.push(vec![]);
                continue;
            }
            ')' => {
                ensure!(stack.len() > 1, "parse_error: unexpected )");
                Node::List(stack.pop().unwrap())
            }
            '"' => {
                let mut s = String::new();
                loop {
                    match chars.next() {
                        Some('"') => break,
                        Some('\\') => match chars.next() {
                            Some('n') => s.push('\n'),
                            Some('t') => s.push('\t'),
                            Some('r') => s.push('\r'),
                            Some(a @ ('"' | '\\')) => s.push(a),
                            Some(a) => {
                                s.push('\\');
                                s.push(a)
                            }
                            None => bail!("parse_error: trailing escape"),
                        },
                        Some(x) => s.push(x),
                        None => bail!("parse_error: unterminated string"),
                    }
                }
                Node::Atom(s)
            }
            ';' => {
                for x in chars.by_ref() {
                    if x == '\n' {
                        break;
                    }
                }
                continue;
            }
            _ => {
                let mut s = String::from(c);
                while let Some(x) =
                    chars.next_if(|x| !x.is_whitespace() && !matches!(x, '(' | ')' | '"'))
                {
                    s.push(x)
                }
                Node::Atom(s)
            }
        };
        stack.last_mut().unwrap().push(node)
    }
    ensure!(
        stack.len() == 1 && stack[0].len() == 1,
        "parse_error: expected one complete document"
    );
    Ok(stack[0].pop().unwrap())
}
// Decimal conversion, independent of binary floating point. KiCad generators can emit
// extra fractional digits. Round to the nearest nm with ties away from zero.
pub fn nm(s: &str) -> Result<i64> {
    Ok(decimal(s)?.0)
}
pub fn decimal(s: &str) -> Result<(i64, bool)> {
    ensure!(s.len() <= 80, "parse_error: coordinate too long");
    let digits = s.strip_prefix(['-', '+']).unwrap_or(s);
    let (mantissa, exp) = if let Some((m, e)) = digits.split_once(['e', 'E']) {
        (
            m,
            e.parse::<i16>()
                .map_err(|_| anyhow::anyhow!("parse_error: invalid exponent"))?,
        )
    } else {
        (digits, 0)
    };
    let (int, frac) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let raw = format!("{int}{frac}");
    ensure!(
        !raw.is_empty() && raw.bytes().all(|b| b.is_ascii_digit()),
        "parse_error: invalid mm coordinate {s}"
    );
    let end = int.len() as i32 + i32::from(exp) + 6;
    let kept = end.clamp(0, raw.len() as i32) as usize;
    let mut count = 0_i64;
    for b in raw[..kept].bytes() {
        count = count * 10 + i64::from(b - b'0');
        ensure!(
            count <= 1_000_000_000_000,
            "parse_error: coordinate out of bounds"
        );
    }
    if count != 0 && end > kept as i32 {
        let padding = (end - kept as i32) as u32;
        count = 10_i64
            .checked_pow(padding)
            .and_then(|v| v.checked_mul(count))
            .ok_or_else(|| anyhow::anyhow!("parse_error: coordinate out of bounds"))?;
    }
    if end >= 0 && raw.as_bytes().get(kept).is_some_and(|&d| d >= b'5') {
        count += 1;
    }
    ensure!(
        count <= 1_000_000_000_000,
        "parse_error: coordinate out of bounds"
    );
    Ok((
        if s.starts_with('-') { -count } else { count },
        raw[kept..].bytes().any(|b| b != b'0'),
    ))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounds_and_precision() {
        assert!(parse(&"(".repeat(130)).is_err());
        assert!(parse("(a (b)").is_err());
        assert!(parse("(a \"test)").is_err());
        assert_eq!(parse("(a \"a\\\"b\\\\c\")").unwrap().at(1), "a\"b\\c");
        assert_eq!(nm("-.000001").unwrap(), -1);
        assert_eq!(decimal("190.49999999999997").unwrap(), (190500000, true));
        assert_eq!(decimal("0.0000001").unwrap(), (0, true));
        assert_eq!(decimal("-1.5e-6").unwrap(), (-2, true));
        assert_eq!(decimal("1.125e2").unwrap(), (112500000, false));
        assert!(decimal("5e60").is_err());
    }
}
