//! Builds the syntax tree. It accepts common SQL spellings when their meaning is clear.

use std::collections::BTreeSet;
use std::sync::Arc;

use super::ast::{AsOf, BinaryOp, Expr, ExprKind, Item, Name, Query, SortKey, Span, Stage};
use super::lexer::{Token, tokenize};
use super::params::Params;
use crate::Value;
use crate::catalog::SQL_WORDS;
use crate::error::{InputError, cut};

type Result<T> = std::result::Result<T, InputError>;

const STAGES: [&str; 7] = ["where", "select", "sort", "group", "agg", "take", "skip"];
/// Deeper nesting could use all of the stack.
const MAX_DEPTH: usize = 64;
/// A chain such as `1 + 1 + 1` makes a tree with one level for each operator. The type check, the
/// plan, the calculation and the drop of a tree call themselves for each level.
const MAX_HEIGHT: usize = 100;
const MAX_OPERATORS: usize = 1000;
/// A row goes from one stage to the next one in a call inside the earlier call.
const MAX_STAGES: usize = 100;
/// A hint for the time of a query.
pub(super) const AS_OF: &str =
    "for example: orders as of \"2026-12-01\", as of today() - 7, or as of change 12";
const MAX_LEN: usize = 64 * 1024;

pub(crate) fn parse(text: &str, params: &Params) -> Result<Query> {
    read_all(text, Parser::query, "'|' and the next stage", Some(params))
}

/// Reads only an expression, as after `where`.
pub(crate) fn formula(text: &str) -> Result<Expr> {
    whole(text, Parser::expr, "the end of the text")
}

pub(super) fn whole<T>(text: &str, read: fn(&mut Parser) -> Result<T>, next: &str) -> Result<T> {
    read_all(text, read, next, None)
}

fn read_all<T>(
    text: &str,
    read: fn(&mut Parser) -> Result<T>,
    next: &str,
    params: Option<&Params>,
) -> Result<T> {
    if text.len() > MAX_LEN {
        return Err(InputError::new(format!("the query is longer than {MAX_LEN} bytes")));
    }
    let mut tokens = tokenize(text)?;
    if let Some(params) = params {
        params.fill(&mut tokens)?;
    }
    let mut parser = Parser { tokens, at: 0, depth: 0, operators: 0 };
    let whole = read(&mut parser)?;
    parser.eat(";");
    match parser.peek() {
        Token::End => Ok(whole),
        _ => Err(parser.unexpected(next)),
    }
}

/// Finds the byte range of the collection and of each stage. A `group` and its `agg` are one stage.
///
/// Only the tokens must be valid, so an editor can use it on a query that is not complete.
pub fn stages(text: &str) -> Result<Vec<Span>> {
    let mut stages: Vec<Span> = Vec::new();
    let mut open_group = false;
    let tokens = tokenize(text)?;
    for part in tokens.split(|(token, _)| *token == Token::Symbol("|")) {
        let part = part.strip_suffix(&[(Token::End, text.len()..text.len())]).unwrap_or(part);
        let (Some((first, start)), Some((_, end))) = (part.first(), part.last()) else { continue };
        let starts_with = |name| matches!(first, Token::Word(w) if w.eq_ignore_ascii_case(name));
        match stages.last_mut() {
            Some(group) if open_group && starts_with("agg") => group.end = end.end,
            _ => stages.push(start.start..end.end),
        }
        open_group = stages.len() > 1 && starts_with("group");
    }
    Ok(stages)
}

/// The names with a `$` in a query, without the `$`. Each value of [`Params`](crate::Params) needs its name there.
///
/// # Errors
///
/// Returns an error when the text has a part that no query can have, such as a text without its end.
pub fn param_names(text: &str) -> Result<BTreeSet<String>> {
    let names = tokenize(text)?.into_iter().filter_map(|(token, _)| match token {
        Token::Param(name) => Some(name),
        _ => None,
    });
    Ok(names.collect())
}

pub(super) struct Parser {
    tokens: Vec<(Token, Span)>,
    at: usize,
    depth: usize,
    operators: usize,
}

impl Parser {
    fn query(&mut self) -> Result<Query> {
        const EXAMPLE: &str = "start with a collection: orders | where total > 100 | take 10";
        let source = match self.name() {
            Ok(name) if !SQL_WORDS.contains(&name.text.to_lowercase().as_str()) => name,
            Ok(name) => {
                return Err(InputError::new("this is SQL, not LobsterQuery")
                    .hint(EXAMPLE)
                    .at(name.span));
            }
            Err(error) => return Err(error.hint(EXAMPLE)),
        };
        let as_of = if self.is_word(0, "as") { Some(self.as_of()?) } else { None };
        let mut stages = Vec::new();
        while self.eat("|") {
            if stages.len() == MAX_STAGES {
                return Err(InputError::new(format!(
                    "a query can have at most {MAX_STAGES} stages"
                ))
                .at(self.span()));
            }
            stages.push(self.stage()?);
        }
        Ok(Query { source, as_of, stages })
    }

    fn as_of(&mut self) -> Result<AsOf> {
        self.at += 1;
        if !self.eat_word("of") {
            return Err(self.unexpected("'of'").hint(AS_OF));
        }
        if self.is_word(0, "change")
            && let Some((Token::Number(digits), _)) = self.tokens.get(self.at + 1)
            && let Ok(change) = digits.parse()
        {
            self.at += 2;
            return Ok(AsOf::Change(change));
        }
        if self.is_word(0, "change")
            && let Some((Token::Value(literal), _)) = self.tokens.get(self.at + 1)
            && let Value::Int(change) = literal.value
            && let Ok(change) = u64::try_from(change)
        {
            self.at += 2;
            return Ok(AsOf::Change(change));
        }
        Ok(AsOf::Time(self.expr().map_err(|error| error.hint(AS_OF))?))
    }

    fn stage(&mut self) -> Result<Stage> {
        let name = self.name()?;
        Ok(match name.text.to_lowercase().as_str() {
            "where" => Stage::Where(self.expr()?),
            "select" => Stage::Select(self.list(Self::item)?),
            "sort" => Stage::Sort(self.list(Self::sort_key)?),
            "take" => Stage::Take(self.count()?),
            "skip" => Stage::Skip(self.count()?),
            "agg" => Stage::Aggregate { keys: Vec::new(), items: self.list(Self::item)? },
            "group" => {
                let keys = self.list(Self::item)?;
                if !(self.eat("|") && self.eat_word("agg")) {
                    let hint = "for example: group status | agg count(), sum(total)";
                    return Err(self.unexpected("'| agg' after group").hint(hint));
                }
                Stage::Aggregate { keys, items: self.list(Self::item)? }
            }
            other => {
                let instead = match other {
                    "limit" | "top" | "head" | "first" => Some("take"),
                    "offset" => Some("skip"),
                    "order" | "orderby" => Some("sort"),
                    "filter" | "having" => Some("where"),
                    "project" | "map" | "fields" => Some("select"),
                    "aggregate" | "summarize" | "stats" => Some("agg"),
                    _ => None,
                };
                let error = match (instead, other) {
                    (Some(stage), _) => InputError::new(format!("unknown stage '{}'", name.text))
                        .hint(format!("use '{stage}'")),
                    (None, "join") => InputError::new("there is no join stage")
                        .hint("follow a link with a dot: orders | select customer.name"),
                    _ => InputError::unknown("stage", &name.text, STAGES),
                };
                return Err(error.at(name.span));
            }
        })
    }

    pub(super) fn list<T>(
        &mut self,
        mut one: impl FnMut(&mut Self) -> Result<T>,
    ) -> Result<Vec<T>> {
        let mut items = vec![one(self)?];
        while self.eat(",") {
            items.push(one(self)?);
        }
        Ok(items)
    }

    fn item(&mut self) -> Result<Item> {
        let named = matches!(self.peek(), Token::Word(_))
            && self.tokens.get(self.at + 1).is_some_and(|(t, _)| *t == Token::Symbol("="));
        let name = if named { Some(self.name()?) } else { None };
        if named {
            self.at += 1;
        }
        Ok(Item { name, expr: self.expr()? })
    }

    fn sort_key(&mut self) -> Result<SortKey> {
        let minus = self.eat("-");
        let expr = self.expr()?;
        let descending = minus || self.eat_word("desc");
        if !descending {
            self.eat_word("asc");
        }
        Ok(SortKey { expr, descending })
    }

    fn count(&mut self) -> Result<u64> {
        if let Token::Number(digits) = self.peek()
            && let Ok(n) = digits.parse()
        {
            self.at += 1;
            return Ok(n);
        }
        if let Token::Value(literal) = self.peek()
            && let Value::Int(n) = literal.value
            && let Ok(n) = u64::try_from(n)
        {
            self.at += 1;
            return Ok(n);
        }
        Err(self.unexpected("a number of rows"))
    }

    pub(super) fn expr(&mut self) -> Result<Expr> {
        self.binary(0)
    }

    /// Precedence climbing. A higher level binds more tightly.
    fn binary(&mut self, min_level: u8) -> Result<Expr> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(self.too_deep());
        }
        let mut left = self.unary()?;
        loop {
            if min_level <= 3 && self.at_in() {
                self.count_operator()?;
                left = self.in_list(left)?;
                self.check_height(&left)?;
                continue;
            }
            let Some((op, level)) = self.operator().filter(|(_, level)| *level >= min_level) else {
                break;
            };
            self.count_operator()?;
            self.at += 1;
            if op == BinaryOp::Matches && !matches!(self.peek(), Token::Text(_) | Token::Value(_)) {
                // The lexer keeps the backslashes only in a text directly after the word, and the
                // limit for patterns counts only these texts.
                return Err(no_pattern(&self.span()));
            }
            let right = self.binary(level + 1)?;
            if matches!(op, BinaryOp::And | BinaryOp::Or) {
                let mut all = vec![left, right];
                while self.operator().is_some_and(|(next, _)| next == op) {
                    self.count_operator()?;
                    self.at += 1;
                    all.push(self.binary(level + 1)?);
                }
                left = balanced(op, all);
                self.check_height(&left)?;
                continue;
            }
            if level == 3 && self.operator().is_some_and(|(_, next)| next == 3) {
                return Err(self.unexpected("'and' or 'or' between two comparisons"));
            }
            let span = left.span.start..right.span.end;
            left = Expr::new(ExprKind::Binary(op, Box::new(left), Box::new(right)), span);
            self.check_height(&left)?;
        }
        self.depth -= 1;
        // `not`, `-` and the parts of a call also make a level.
        self.check_height(&left)?;
        Ok(left)
    }

    fn check_height(&self, expr: &Expr) -> Result<()> {
        if expr.height > MAX_HEIGHT { Err(self.too_deep()) } else { Ok(()) }
    }

    fn too_deep(&self) -> InputError {
        InputError::new("the expression is too deep").by_version().at(self.span())
    }

    fn count_operator(&mut self) -> Result<()> {
        self.operators += 1;
        if self.operators <= MAX_OPERATORS {
            return Ok(());
        }
        Err(InputError::new("the query has too many operators")
            .hint("use a list: status in [\"a\", \"b\"]")
            .at(self.span()))
    }

    fn operator(&self) -> Option<(BinaryOp, u8)> {
        Some(match self.peek() {
            Token::Symbol(symbol) => match *symbol {
                "||" => (BinaryOp::Or, 1),
                "&&" => (BinaryOp::And, 2),
                "=" | "==" => (BinaryOp::Eq, 3),
                "!=" | "<>" => (BinaryOp::Ne, 3),
                "<" => (BinaryOp::Lt, 3),
                "<=" => (BinaryOp::Le, 3),
                ">" => (BinaryOp::Gt, 3),
                ">=" => (BinaryOp::Ge, 3),
                "+" => (BinaryOp::Add, 4),
                "-" => (BinaryOp::Sub, 4),
                "*" => (BinaryOp::Mul, 5),
                "/" => (BinaryOp::Div, 5),
                _ => return None,
            },
            Token::Word(word) => match word.to_lowercase().as_str() {
                "or" => (BinaryOp::Or, 1),
                "and" => (BinaryOp::And, 2),
                "contains" => (BinaryOp::Contains, 3),
                "starts_with" => (BinaryOp::StartsWith, 3),
                "matches" => (BinaryOp::Matches, 3),
                _ => return None,
            },
            _ => return None,
        })
    }

    fn at_in(&self) -> bool {
        self.is_word(0, "in") || self.is_word(0, "not") && self.is_word(1, "in")
    }

    fn in_list(&mut self, left: Expr) -> Result<Expr> {
        let negated = self.eat_word("not");
        self.at += 1;
        if let Token::List(values) = self.peek() {
            let (values, span) = (Arc::clone(values), self.span());
            self.at += 1;
            let item =
                |literal: &Arc<_>| Expr::new(ExprKind::Literal(Arc::clone(literal)), span.clone());
            let items = values.iter().map(item).collect();
            return Ok(is_in(left, items, negated, span.end));
        }
        let close = if self.eat("[") {
            "]"
        } else if self.eat("(") {
            ")"
        } else {
            return Err(self.unexpected("a list such as [1, 2]"));
        };
        let items = self.list(Self::expr)?;
        self.expect(close)?;
        Ok(is_in(left, items, negated, self.previous_end()))
    }

    fn unary(&mut self) -> Result<Expr> {
        let start = self.span().start;
        if self.eat_word("not") || self.eat("!") {
            // `not a = b` is `not (a = b)`.
            let inner = self.binary(3)?;
            let span = start..inner.span.end;
            return Ok(Expr::new(ExprKind::Not(Box::new(inner)), span));
        }
        if self.eat("-") {
            let inner = self.binary(6)?;
            let span = start..inner.span.end;
            return Ok(Expr::new(ExprKind::Negate(Box::new(inner)), span));
        }
        self.primary()
    }

    fn primary(&mut self) -> Result<Expr> {
        let span = self.span();
        let literal = |value: Value<'static>| ExprKind::Literal(Arc::new(value.into()));
        let kind = match self.peek().clone() {
            Token::Text(text) => literal(Value::Str(text.into())),
            Token::Number(digits) => literal(number(&digits, &span)?),
            Token::Value(literal) => ExprKind::Literal(literal),
            Token::Word(word) => match word.to_lowercase().as_str() {
                "true" => literal(Value::Bool(true)),
                "false" => literal(Value::Bool(false)),
                "null" => literal(Value::Null),
                _ => return self.path_or_call(),
            },
            Token::Symbol("(") => {
                self.at += 1;
                let mut inner = self.expr()?;
                self.expect(")")?;
                inner.span = span.start..self.previous_end();
                return Ok(inner);
            }
            _ => return Err(self.unexpected("a field or a value")),
        };
        self.at += 1;
        Ok(Expr::new(kind, span))
    }

    fn path_or_call(&mut self) -> Result<Expr> {
        let first = self.name()?;
        let start = first.span.start;
        let kind = if self.eat("(") {
            let args = if self.eat(")") {
                Vec::new()
            } else {
                let args = self.list(Self::expr)?;
                self.expect(")")?;
                args
            };
            ExprKind::Call(first, args)
        } else {
            let mut path = vec![first];
            while self.eat(".") {
                path.push(self.name()?);
            }
            ExprKind::Path(path)
        };
        Ok(Expr::new(kind, start..self.previous_end()))
    }

    pub(super) fn name(&mut self) -> Result<Name> {
        match self.peek() {
            Token::Word(word) => {
                let name = Name { text: word.clone(), span: self.span() };
                self.at += 1;
                Ok(name)
            }
            _ => Err(self.unexpected("a name")),
        }
    }

    pub(super) fn skip_token(&mut self) {
        self.at += 1;
    }

    pub(super) fn peek(&self) -> &Token {
        &self.tokens[self.at].0
    }

    pub(super) fn span(&self) -> Span {
        self.tokens[self.at].1.clone()
    }

    fn previous_end(&self) -> usize {
        self.tokens[self.at.saturating_sub(1)].1.end
    }

    pub(super) fn eat(&mut self, symbol: &str) -> bool {
        let found = matches!(self.peek(), Token::Symbol(s) if *s == symbol);
        self.at += usize::from(found);
        found
    }

    pub(super) fn eat_word(&mut self, word: &str) -> bool {
        let found = self.is_word(0, word);
        self.at += usize::from(found);
        found
    }

    fn is_word(&self, ahead: usize, word: &str) -> bool {
        matches!(self.tokens.get(self.at + ahead), Some((Token::Word(w), _)) if w.eq_ignore_ascii_case(word))
    }

    pub(super) fn expect(&mut self, symbol: &str) -> Result<()> {
        if self.eat(symbol) { Ok(()) } else { Err(self.unexpected(&format!("'{symbol}'"))) }
    }

    pub(super) fn is_end(&self) -> bool {
        *self.peek() == Token::End
    }

    pub(super) fn unexpected(&self, expected: &str) -> InputError {
        let found = match self.peek() {
            Token::Param(name) => {
                let error = format!("${} works only as a value in a query", cut(name));
                return InputError::new(error).at(self.span());
            }
            Token::Value(..) => "a parameter".to_owned(),
            Token::List(_) => "a parameter with a list".to_owned(),
            Token::Word(w) | Token::Number(w) => format!("'{}'", cut(w)),
            Token::Text(t) => format!("text '{}'", cut(t)),
            Token::Symbol(s) => format!("'{s}'"),
            Token::End => "the end of the query".to_owned(),
        };
        let error = InputError::new(format!("expected {expected}, found {found}"));
        match self.peek() {
            Token::Text(_) => error.public(format!("expected {expected}, found a text")),
            Token::Number(_) => error.public(format!("expected {expected}, found a number")),
            _ => error,
        }
        .at(self.span())
    }
}

fn is_in(left: Expr, items: Vec<Expr>, negated: bool, end: usize) -> Expr {
    let span = left.span.start..end;
    let inside = Expr::new(ExprKind::In(Box::new(left), items), span.clone());
    if negated { Expr::new(ExprKind::Not(Box::new(inside)), span) } else { inside }
}

/// Joins a chain of `and`, or one of `or`, in the same order and with few levels. A program can
/// make a long chain.
fn balanced(op: BinaryOp, mut all: Vec<Expr>) -> Expr {
    while all.len() > 1 {
        let mut parts = all.into_iter();
        let mut joined = Vec::with_capacity(parts.len().div_ceil(2));
        while let Some(left) = parts.next() {
            joined.push(match parts.next() {
                Some(right) => {
                    let span = left.span.start..right.span.end;
                    Expr::new(ExprKind::Binary(op, Box::new(left), Box::new(right)), span)
                }
                None => left,
            });
        }
        all = joined;
    }
    all.remove(0)
}

fn number(digits: &str, span: &Span) -> Result<Value<'static>> {
    let value = if digits.contains(['.', 'e', 'E']) {
        // A decimal has no exponent, and at most nine digits after the point.
        let exact = digits.parse().ok().map(Value::Decimal);
        let float = || digits.parse().ok().filter(|v: &f64| v.is_finite()).map(Value::Float);
        exact.or_else(float)
    } else {
        digits.parse().ok().map(Value::Int)
    };
    value.ok_or_else(|| {
        let error = InputError::new(format!("the number {} is too large", cut(digits)));
        error.public("a number is too large").at(span.clone())
    })
}

pub(super) fn no_pattern(at: &Span) -> InputError {
    InputError::new("matches needs a pattern in quotes directly after it")
        .hint("for example: code matches \"[A-Z]{2}\\d+\"")
        .at(at.clone())
}

#[cfg(test)]
mod tests {
    use super::stages;

    #[test]
    fn stages_keep_a_group_with_its_agg() {
        let text = "orders | where note = 'a | b' | group status | agg count() | take 5 |";
        let parts: Vec<&str> =
            stages(text).expect("the text is valid").into_iter().map(|s| &text[s]).collect();
        let expected = ["orders", "where note = 'a | b'", "group status | agg count()", "take 5"];
        assert_eq!(parts, expected);
    }
}
