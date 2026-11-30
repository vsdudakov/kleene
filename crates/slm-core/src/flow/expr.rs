//! `when` expressions: facts joined by `&` and `|`, negated by `!`, grouped
//! by parentheses, a counter compared with `<`, `<=`, `>`, `>=`, `==`, `!=`.
//! A bare counter is true when above zero.

use super::facts::{self, Facts};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Expr {
    Fact(String),
    Compare(String, Op, i64),
    Not(Box<Expr>),
    And(Box<Expr>, Box<Expr>),
    Or(Box<Expr>, Box<Expr>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
    Ne,
}

impl Expr {
    pub fn holds(&self, f: &Facts) -> bool {
        match self {
            Expr::Fact(name) => f.flag(name) || f.counter(name) > 0,
            Expr::Compare(name, op, n) => {
                let v = f.counter(name);
                match op {
                    Op::Lt => v < *n,
                    Op::Le => v <= *n,
                    Op::Gt => v > *n,
                    Op::Ge => v >= *n,
                    Op::Eq => v == *n,
                    Op::Ne => v != *n,
                }
            }
            Expr::Not(e) => !e.holds(f),
            Expr::And(a, b) => a.holds(f) && b.holds(f),
            Expr::Or(a, b) => a.holds(f) || b.holds(f),
        }
    }

    /// The fact names it reads.
    pub fn names(&self) -> Vec<&str> {
        match self {
            Expr::Fact(n) | Expr::Compare(n, _, _) => vec![n],
            Expr::Not(e) => e.names(),
            Expr::And(a, b) | Expr::Or(a, b) => [a.names(), b.names()].concat(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Token {
    Name(String),
    Number(i64),
    Op(Op),
    And,
    Or,
    Not,
    Open,
    Close,
}

pub fn parse(text: &str) -> Result<Expr, String> {
    let tokens = tokenize(text)?;
    let mut parser = Parser { tokens, at: 0 };
    let expr = parser.or()?;
    if parser.at != parser.tokens.len() {
        return Err(format!("unexpected `{:?}` in `{text}`", parser.tokens[parser.at]));
    }
    for name in expr.names() {
        if !facts::is_known(name) {
            return Err(format!("unknown fact `{name}`"));
        }
    }
    Ok(expr)
}

fn tokenize(text: &str) -> Result<Vec<Token>, String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        let (token, used) = match (c, next) {
            (' ' | '\t', _) => {
                i += 1;
                continue;
            }
            ('&', Some('&')) => (Token::And, 2),
            ('|', Some('|')) => (Token::Or, 2),
            ('&', _) => (Token::And, 1),
            ('|', _) => (Token::Or, 1),
            ('!', Some('=')) => (Token::Op(Op::Ne), 2),
            ('!', _) => (Token::Not, 1),
            ('(', _) => (Token::Open, 1),
            (')', _) => (Token::Close, 1),
            ('<', Some('=')) => (Token::Op(Op::Le), 2),
            ('>', Some('=')) => (Token::Op(Op::Ge), 2),
            ('=', Some('=')) => (Token::Op(Op::Eq), 2),
            ('<', _) => (Token::Op(Op::Lt), 1),
            ('>', _) => (Token::Op(Op::Gt), 1),
            _ if c.is_ascii_digit() => {
                let end = (i..chars.len()).find(|&j| !chars[j].is_ascii_digit()).unwrap_or(chars.len());
                let n: String = chars[i..end].iter().collect();
                (Token::Number(n.parse().map_err(|_| format!("bad number `{n}`"))?), end - i)
            }
            _ if c.is_alphanumeric() || c == '_' => {
                let end = (i..chars.len()).find(|&j| !is_name_char(chars[j])).unwrap_or(chars.len());
                (Token::Name(chars[i..end].iter().collect()), end - i)
            }
            _ => return Err(format!("unexpected `{c}` in `{text}`")),
        };
        out.push(token);
        i += used;
    }
    Ok(out)
}

fn is_name_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '.' | ':' | '-')
}

struct Parser {
    tokens: Vec<Token>,
    at: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at)
    }

    fn take(&mut self) -> Option<Token> {
        let t = self.tokens.get(self.at).cloned();
        self.at += 1;
        t
    }

    fn or(&mut self) -> Result<Expr, String> {
        let mut left = self.and()?;
        while self.peek() == Some(&Token::Or) {
            self.at += 1;
            left = Expr::Or(Box::new(left), Box::new(self.and()?));
        }
        Ok(left)
    }

    fn and(&mut self) -> Result<Expr, String> {
        let mut left = self.unary()?;
        while self.peek() == Some(&Token::And) {
            self.at += 1;
            left = Expr::And(Box::new(left), Box::new(self.unary()?));
        }
        Ok(left)
    }

    fn unary(&mut self) -> Result<Expr, String> {
        match self.take() {
            Some(Token::Not) => Ok(Expr::Not(Box::new(self.unary()?))),
            Some(Token::Open) => {
                let inner = self.or()?;
                match self.take() {
                    Some(Token::Close) => Ok(inner),
                    _ => Err("a `(` is not closed".into()),
                }
            }
            Some(Token::Name(name)) => self.comparison(name),
            other => Err(format!("expected a fact, found {other:?}")),
        }
    }

    fn comparison(&mut self, name: String) -> Result<Expr, String> {
        let Some(Token::Op(op)) = self.peek().cloned() else { return Ok(Expr::Fact(name)) };
        self.at += 1;
        match self.take() {
            Some(Token::Number(n)) => Ok(Expr::Compare(name, op, n)),
            _ => Err(format!("`{name}` is compared with something that is not a number")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts() -> Facts {
        let mut f = Facts::default();
        f.set("check.fails");
        f.set("model.outcome:ask");
        f.put("turns", 3);
        f
    }

    #[test]
    fn evaluates_flags_counters_and_logic() {
        let f = facts();
        let holds = |s: &str| parse(s).unwrap().holds(&f);
        assert!(holds("check.fails"));
        assert!(holds("check.fails & turns < 8"));
        assert!(!holds("check.passes | turns >= 4"));
        assert!(holds("!check.passes && (turns == 3 || loops > 0)"));
        assert!(holds("turns"));
        assert!(!holds("loops"));
        assert!(holds("model.outcome:ask"));
        assert!(holds("true"));
        assert!(holds("turns != 2"));
    }

    #[test]
    fn rejects_what_it_cannot_read() {
        assert!(parse("check.fail").unwrap_err().contains("unknown fact"));
        assert!(parse("turns < x").is_err());
        assert!(parse("(check.fails").is_err());
        assert!(parse("check.fails check.passes").is_err());
        assert!(parse("check.fails $").is_err());
    }
}
