use std::fmt;
use std::str::FromStr;

use crate::LoreQuery;
use crate::database::folded;
use crate::query::{Check, Expr, FieldTest, Op, Operand};

/// Why a query text was not understood, and where.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoreQueryError {
    message: String,
    offset: usize,
}

impl LoreQueryError {
    fn new(offset: usize, message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            offset,
        }
    }

    /// How many bytes into the text the trouble is.
    pub fn offset(&self) -> usize {
        self.offset
    }
}

impl fmt::Display for LoreQueryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} (at byte {})", self.message, self.offset)
    }
}

impl std::error::Error for LoreQueryError {}

impl FromStr for LoreQuery {
    type Err = LoreQueryError;

    fn from_str(text: &str) -> Result<Self, LoreQueryError> {
        let mut parser = Parser {
            tokens: Lexer::new(text).tokens()?,
            next: 0,
            end: text.len(),
        };
        let expr = parser.or()?;
        match parser.peek() {
            None => Ok(Self { expr }),
            Some(_) => Err(parser.error("this doesn't fit here: join tests with && or ||")),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Word(String),
    Quoted(String),
    Op(Op),
    And,
    Or,
    Not,
    OpenRound,
    CloseRound,
    OpenSquare,
    CloseSquare,
    Comma,
    Dot,
}

struct Placed {
    token: Token,
    offset: usize,
}

struct Mark {
    written: &'static str,
    token: Token,
}

impl Mark {
    const fn new(written: &'static str, token: Token) -> Self {
        Self { written, token }
    }
}

struct Lexer<'a> {
    text: &'a str,
    offset: usize,
    placed: Vec<Placed>,
}

impl<'a> Lexer<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            text,
            offset: 0,
            placed: Vec::new(),
        }
    }

    fn rest(&self) -> &'a str {
        &self.text[self.offset..]
    }

    fn push(&mut self, token: Token, length: usize) {
        self.placed.push(Placed {
            token,
            offset: self.offset,
        });
        self.offset += length;
    }

    fn in_value(&self) -> bool {
        let before = self.placed.iter().rev().map(|placed| &placed.token);
        matches!(
            before
                .skip_while(|token| matches!(token, Token::Word(_)))
                .next(),
            Some(Token::Op(_) | Token::OpenSquare | Token::Comma)
        )
    }

    fn tokens(mut self) -> Result<Vec<Placed>, LoreQueryError> {
        while let Some(first) = self.rest().chars().next() {
            if first.is_whitespace() {
                self.offset += first.len_utf8();
            } else if first == '#' {
                break;
            } else if !self.symbol() {
                self.value(first)?;
            }
        }
        Ok(self.placed)
    }

    fn symbol(&mut self) -> bool {
        const MARKS: [Mark; 16] = [
            Mark::new("&&", Token::And),
            Mark::new("||", Token::Or),
            Mark::new("!=", Token::Op(Op::Ne)),
            Mark::new("==", Token::Op(Op::Eq)),
            Mark::new("<=", Token::Op(Op::Le)),
            Mark::new(">=", Token::Op(Op::Ge)),
            Mark::new("!", Token::Not),
            Mark::new("=", Token::Op(Op::Eq)),
            Mark::new("<", Token::Op(Op::Lt)),
            Mark::new(">", Token::Op(Op::Gt)),
            Mark::new("(", Token::OpenRound),
            Mark::new(")", Token::CloseRound),
            Mark::new("[", Token::OpenSquare),
            Mark::new("]", Token::CloseSquare),
            Mark::new(",", Token::Comma),
            Mark::new(".", Token::Dot),
        ];
        let rest = self.rest();
        let link = rest.starts_with("[[") && !rest.starts_with("[[[");
        let decimal = rest.starts_with('.') && self.in_value();
        if link || decimal {
            return false;
        }
        let Some(mark) = MARKS
            .into_iter()
            .find(|mark| rest.starts_with(mark.written))
        else {
            return false;
        };
        self.push(mark.token, mark.written.len());
        true
    }

    fn value(&mut self, first: char) -> Result<(), LoreQueryError> {
        let rest = self.rest();
        if first == '[' {
            let length = rest.find("]]").map_or(rest.len(), |end| end + 2);
            self.push(Token::Quoted(rest[..length].to_string()), length);
            return Ok(());
        }
        if first == '"' || first == '\'' {
            let Some(end) = rest[1..].find(first) else {
                return Err(LoreQueryError::new(
                    self.offset,
                    format!("this {first} quote is never closed"),
                ));
            };
            self.push(Token::Quoted(rest[1..=end].to_string()), end + 2);
            return Ok(());
        }
        if first.is_alphanumeric() || first == '_' || first == '-' {
            self.word();
            return Ok(());
        }
        let hint = match self.in_value() {
            true => ": put a value with marks in it in quotes, \"like this\"",
            false => "",
        };
        Err(LoreQueryError::new(
            self.offset,
            format!("'{first}' is unexpected{hint}"),
        ))
    }

    fn word(&mut self) {
        let rest = self.rest();
        let value = self.in_value();
        let inside = |at: usize, c: char| {
            let next = rest[at + c.len_utf8()..].chars().next();
            c.is_alphanumeric()
                || matches!(c, '_' | '-')
                || (value && matches!(c, '.' | '/' | ':' | '+'))
                || (matches!(c, '\'' | '’') && next.is_some_and(char::is_alphanumeric))
        };
        let length = rest
            .char_indices()
            .find(|&(at, c)| !inside(at, c))
            .map_or(rest.len(), |(at, _)| at);
        let token = match &rest[..length] {
            "and" | "AND" => Token::And,
            "or" | "OR" => Token::Or,
            "not" | "NOT" => Token::Not,
            "contains" => Token::Op(Op::Contains),
            "in" => Token::Op(Op::In),
            word => Token::Word(word.to_string()),
        };
        self.push(token, length);
    }
}

struct Parser {
    tokens: Vec<Placed>,
    next: usize,
    end: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.next).map(|placed| &placed.token)
    }

    fn take(&mut self, token: &Token) -> bool {
        let found = self.peek() == Some(token);
        self.next += usize::from(found);
        found
    }

    fn error(&self, message: &str) -> LoreQueryError {
        let offset = self
            .tokens
            .get(self.next)
            .map_or(self.end, |placed| placed.offset);
        LoreQueryError::new(offset, message)
    }

    fn or(&mut self) -> Result<Expr, LoreQueryError> {
        let mut expr = self.and()?;
        while self.take(&Token::Or) {
            expr = Expr::Or(Box::new(expr), Box::new(self.and()?));
        }
        Ok(expr)
    }

    fn and(&mut self) -> Result<Expr, LoreQueryError> {
        let mut expr = self.not()?;
        while self.take(&Token::And) {
            expr = Expr::And(Box::new(expr), Box::new(self.not()?));
        }
        Ok(expr)
    }

    fn not(&mut self) -> Result<Expr, LoreQueryError> {
        if self.take(&Token::Not) {
            return Ok(Expr::Not(Box::new(self.not()?)));
        }
        if self.take(&Token::OpenRound) {
            let expr = self.or()?;
            return match self.take(&Token::CloseRound) {
                true => Ok(expr),
                false => Err(self.error("a ')' is missing")),
            };
        }
        self.test()
    }

    fn test(&mut self) -> Result<Expr, LoreQueryError> {
        let first = self.name("a test should start here, with a trait or a field")?;
        let head = self.take(&Token::Dot).then(|| first.clone());
        let field = match head {
            Some(_) => self.name("a field's name should follow the dot")?,
            None => first.clone(),
        };
        let check = match self.peek() {
            Some(&Token::Op(op)) => {
                self.next += 1;
                Check::Compare {
                    op,
                    values: self.values(op)?,
                }
            }
            _ if head.is_some() => Check::Present,
            _ if first.starts_with(char::is_uppercase) => return Ok(Expr::Trait(folded(&first))),
            _ => return Ok(Expr::Word(folded(&first))),
        };
        Ok(Expr::Field(FieldTest {
            head,
            field: field.to_lowercase(),
            check,
        }))
    }

    fn name(&mut self, missing: &str) -> Result<String, LoreQueryError> {
        if let Some(Token::Quoted(name)) = self.peek()
            && !name.is_empty()
            && !name.starts_with("[[")
        {
            let name = name.clone();
            self.next += 1;
            return Ok(name);
        }
        let words: Vec<String> = self.tokens[self.next.min(self.tokens.len())..]
            .iter()
            .map_while(|placed| match &placed.token {
                Token::Word(word) => Some(word.clone()),
                _ => None,
            })
            .collect();
        let after = self.tokens.get(self.next + words.len());
        let compared = matches!(after.map(|placed| &placed.token), Some(Token::Op(_)));
        let taken = if compared { words.len() } else { 1 };
        match words.get(..taken) {
            Some(name) if taken > 0 => {
                self.next += taken;
                Ok(name.join(" "))
            }
            _ => Err(self.error(missing)),
        }
    }

    fn values(&mut self, op: Op) -> Result<Vec<Operand>, LoreQueryError> {
        if op != Op::In {
            return Ok(vec![self.value()?]);
        }
        if !self.take(&Token::OpenSquare) {
            return Err(self.error("'in' needs a list: in [a, b]"));
        }
        let mut values = Vec::new();
        while !self.take(&Token::CloseSquare) {
            values.push(self.value()?);
            if !self.take(&Token::Comma) && self.peek() != Some(&Token::CloseSquare) {
                return Err(self.error("a ',' or a ']' should follow"));
            }
        }
        Ok(values)
    }

    fn value(&mut self) -> Result<Operand, LoreQueryError> {
        if let Some(Token::Quoted(text)) = self.peek() {
            let value = Operand::new(text);
            self.next += 1;
            return Ok(value);
        }
        let mut words = Vec::new();
        while let Some(Token::Word(word)) = self.peek() {
            words.push(word.clone());
            self.next += 1;
        }
        match words.is_empty() {
            true => Err(self.error("a value should follow")),
            false => Ok(Operand::new(&words.join(" "))),
        }
    }
}
