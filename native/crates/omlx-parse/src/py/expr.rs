// SPDX-License-Identifier: Apache-2.0
//! The Python expression subset: `ast.parse(mode="eval")`, `ast.literal_eval` and `ast.unparse`.

use std::sync::OnceLock;

use super::expr_lex::{Tok, syntax, tokenize};
use super::num::float_repr;
use super::{PyDict, PyErr, PyErrKind, PyInt, PyValue};

pub use super::expr_lex::MAX_BRACKET_DEPTH;

/// Deepest node nesting `ast.unparse` renders: a 331-term `1+...+1` chain renders, 332 is `RecursionError`.
pub const MAX_UNPARSE_DEPTH: usize = 330;

// Deepest node nesting `ast.parse` turns into Python objects (a 9997-term chain parses, 9998 fails).
const MAX_AST_DEPTH: u32 = 9997;

/// A parsed Python expression (the subset `ast.parse(text, mode="eval")` produces for model output).
///
/// `Expr` drops iteratively (trees reach 9997 levels), so fields are borrowed, not moved out by pattern;
/// the derived `Clone`, `PartialEq` and `Debug` recurse and are meant for shallow trees.
#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
    /// None, True, False, int, float, str and Ellipsis (`Opaque("ellipsis")`).
    Constant(PyValue),
    /// A str constant written with a lowercase `u` prefix (`kind == "u"`).
    UStr(String),
    /// A bytes constant; `literal_eval` yields `Opaque("bytes")`.
    Bytes(Vec<u8>),
    /// An imaginary constant `<imag>j`; `literal_eval` yields `Opaque("complex")`.
    Imaginary(f64),
    Name(String),
    Attribute(Box<Expr>, String),
    Call {
        func: Box<Expr>,
        args: Vec<Expr>,
        keywords: Vec<Keyword>,
    },
    List(Vec<Expr>),
    Tuple(Vec<Expr>),
    Set(Vec<Expr>),
    /// A `None` key is `**mapping`.
    Dict(Vec<(Option<Expr>, Expr)>),
    Starred(Box<Expr>),
    UnaryOp(UnaryOp, Box<Expr>),
    BinOp(Box<Expr>, BinOp, Box<Expr>),
    BoolOp(BoolOp, Vec<Expr>),
    Compare(Box<Expr>, Vec<(CmpOp, Expr)>),
    IfExp {
        test: Box<Expr>,
        body: Box<Expr>,
        orelse: Box<Expr>,
    },
    Subscript(Box<Expr>, Box<Expr>),
    Slice(Option<Box<Expr>>, Option<Box<Expr>>, Option<Box<Expr>>),
}

// Calls `f` on each direct child expression of `e`.
fn for_each_child<'a>(e: &'a Expr, f: &mut impl FnMut(&'a Expr)) {
    match e {
        Expr::Constant(_) | Expr::UStr(_) | Expr::Bytes(_) | Expr::Imaginary(_) | Expr::Name(_) => {
        }
        Expr::Attribute(v, _) | Expr::Starred(v) | Expr::UnaryOp(_, v) => f(v),
        Expr::Call {
            func,
            args,
            keywords,
        } => {
            f(func);
            args.iter().for_each(&mut *f);
            keywords.iter().for_each(|k| f(&k.value));
        }
        Expr::List(v) | Expr::Tuple(v) | Expr::Set(v) | Expr::BoolOp(_, v) => {
            v.iter().for_each(f);
        }
        Expr::Dict(items) => {
            for (k, v) in items {
                if let Some(k) = k {
                    f(k);
                }
                f(v);
            }
        }
        Expr::Compare(left, pairs) => {
            f(left);
            pairs.iter().for_each(|(_, v)| f(v));
        }
        Expr::BinOp(a, _, b) | Expr::Subscript(a, b) => {
            f(a);
            f(b);
        }
        Expr::IfExp { test, body, orelse } => {
            f(body);
            f(test);
            f(orelse);
        }
        Expr::Slice(a, b, c) => [a, b, c].into_iter().flatten().for_each(|v| f(v)),
    }
}

fn nests_deeper_than(e: &Expr, limit: usize) -> bool {
    let mut stack = vec![(e, 1usize)];
    while let Some((e, d)) = stack.pop() {
        if d > limit {
            return true;
        }
        for_each_child(e, &mut |c| stack.push((c, d + 1)));
    }
    false
}

fn take(slot: &mut Box<Expr>) -> Expr {
    std::mem::replace(&mut **slot, Expr::Constant(PyValue::None))
}

// Moves the children of `e` into `out`, leaving `e` a shallow node.
fn take_children(e: &mut Expr, out: &mut Vec<Expr>) {
    match e {
        Expr::Constant(_) | Expr::UStr(_) | Expr::Bytes(_) | Expr::Imaginary(_) | Expr::Name(_) => {
        }
        Expr::Attribute(v, _) | Expr::Starred(v) | Expr::UnaryOp(_, v) => out.push(take(v)),
        Expr::Call {
            func,
            args,
            keywords,
        } => {
            out.push(take(func));
            out.append(args);
            out.extend(keywords.drain(..).map(|k| k.value));
        }
        Expr::List(v) | Expr::Tuple(v) | Expr::Set(v) | Expr::BoolOp(_, v) => out.append(v),
        Expr::Dict(items) => {
            for (k, v) in items.drain(..) {
                out.extend(k);
                out.push(v);
            }
        }
        Expr::Compare(left, pairs) => {
            out.push(take(left));
            out.extend(pairs.drain(..).map(|(_, v)| v));
        }
        Expr::BinOp(a, _, b) | Expr::Subscript(a, b) => {
            out.push(take(a));
            out.push(take(b));
        }
        Expr::IfExp { test, body, orelse } => {
            out.push(take(test));
            out.push(take(body));
            out.push(take(orelse));
        }
        Expr::Slice(a, b, c) => out.extend([a, b, c].into_iter().flatten().map(take)),
    }
}

// Iterative, so a tree as deep as `ast.parse` allows drops on any stack.
impl Drop for Expr {
    fn drop(&mut self) {
        let mut pending = Vec::new();
        take_children(self, &mut pending);
        while let Some(mut e) = pending.pop() {
            take_children(&mut e, &mut pending);
        }
    }
}

/// A keyword argument; `arg` is `None` for `**kwargs`.
#[derive(Clone, Debug, PartialEq)]
pub struct Keyword {
    pub arg: Option<String>,
    pub value: Expr,
}

/// Unary operators.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnaryOp {
    Not,
    Neg,
    Pos,
    Invert,
}

/// Binary operators.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mult,
    MatMult,
    Div,
    FloorDiv,
    Mod,
    Pow,
    LShift,
    RShift,
    BitOr,
    BitXor,
    BitAnd,
}

/// Boolean operators.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoolOp {
    And,
    Or,
}

/// Comparison operators.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CmpOp {
    Eq,
    NotEq,
    Lt,
    LtE,
    Gt,
    GtE,
    Is,
    IsNot,
    In,
    NotIn,
}

const KEYWORDS: [&str; 35] = [
    "False", "None", "True", "and", "as", "assert", "async", "await", "break", "class", "continue",
    "def", "del", "elif", "else", "except", "finally", "for", "from", "global", "if", "import",
    "in", "is", "lambda", "nonlocal", "not", "or", "pass", "raise", "return", "try", "while",
    "with", "yield",
];

const BINARY_LEVELS: [&[(&str, BinOp)]; 6] = [
    &[("|", BinOp::BitOr)],
    &[("^", BinOp::BitXor)],
    &[("&", BinOp::BitAnd)],
    &[("<<", BinOp::LShift), (">>", BinOp::RShift)],
    &[("+", BinOp::Add), ("-", BinOp::Sub)],
    &[
        ("*", BinOp::Mult),
        ("@", BinOp::MatMult),
        ("/", BinOp::Div),
        ("//", BinOp::FloorDiv),
        ("%", BinOp::Mod),
    ],
];

// An expression and its node depth (a leaf is 1).
struct N {
    e: Expr,
    d: u32,
}

struct Parser {
    toks: Vec<Tok>,
    pos: usize,
    too_deep: bool,
    unsupported: bool,
}

// Inputs nesting deeper than these run on a worker thread with `WORKER_STACK`: a debug
// build needs about 20 KiB of stack per bracket level to parse and 10 KiB per level to evaluate or unparse.
const INLINE_BRACKETS: usize = 8;
const INLINE_DEPTH: usize = 16;
const WORKER_STACK: usize = 16 << 20;

fn on_worker<T: Send, E: Send + From<PyErr>>(
    f: impl FnOnce() -> Result<T, E> + Send,
) -> Result<T, E> {
    std::thread::scope(|scope| {
        let handle = std::thread::Builder::new()
            .stack_size(WORKER_STACK)
            .spawn_scoped(scope, f)
            .map_err(|e| PyErr::new(PyErrKind::RecursionError, e.to_string()))?;
        handle
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    })
}

/// Why `parse_eval_classified` failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParseFailure {
    /// The parse stopped at Python syntax outside the subset: `lambda`, an
    /// f-string, a comprehension, `:=`, `await` or `yield`.
    Unsupported(PyErr),
    /// Any other failure.
    Invalid(PyErr),
}

impl ParseFailure {
    /// The exception `parse_eval` reports.
    pub fn into_err(self) -> PyErr {
        match self {
            ParseFailure::Unsupported(e) | ParseFailure::Invalid(e) => e,
        }
    }
}

impl From<PyErr> for ParseFailure {
    fn from(e: PyErr) -> Self {
        ParseFailure::Invalid(e)
    }
}

/// `ast.parse(text, mode="eval").body`; `SyntaxError` on failure.
pub fn parse_eval(text: &str) -> Result<Expr, PyErr> {
    parse_eval_classified(text).map_err(ParseFailure::into_err)
}

/// `parse_eval`, telling syntax outside the subset from any other failure.
pub fn parse_eval_classified(text: &str) -> Result<Expr, ParseFailure> {
    let (toks, brackets) = tokenize(text)?;
    if brackets <= INLINE_BRACKETS {
        parse_tokens(toks)
    } else {
        on_worker(move || parse_tokens(toks))
    }
}

fn parse_tokens(toks: Vec<Tok>) -> Result<Expr, ParseFailure> {
    let mut p = Parser {
        toks,
        pos: 0,
        too_deep: false,
        unsupported: false,
    };
    p.body().map_err(|e| {
        if p.unsupported {
            ParseFailure::Unsupported(e)
        } else {
            ParseFailure::Invalid(e)
        }
    })
}

fn leaf(e: Expr) -> N {
    N { e, d: 1 }
}

impl Parser {
    fn body(&mut self) -> Result<Expr, PyErr> {
        let first = self.expression()?;
        let body = if self.is_op(",") {
            let mut items = vec![first];
            while self.eat_op(",") {
                if matches!(self.peek(), Tok::Newline | Tok::End) {
                    break;
                }
                items.push(self.expression()?);
            }
            self.seq(items, Expr::Tuple)
        } else {
            first
        };
        while matches!(self.peek(), Tok::Newline) {
            self.pos += 1;
        }
        if !matches!(self.peek(), Tok::End) {
            return Err(syntax("invalid syntax"));
        }
        if self.too_deep {
            return Err(PyErr::new(
                PyErrKind::RecursionError,
                "maximum recursion depth exceeded during ast construction",
            ));
        }
        Ok(body.e)
    }

    fn peek(&self) -> &Tok {
        self.peek_at(0)
    }

    fn peek_at(&self, k: usize) -> &Tok {
        self.toks.get(self.pos + k).unwrap_or(&Tok::End)
    }

    fn bump(&mut self) -> Tok {
        let tok = self.peek().clone();
        self.pos += 1;
        tok
    }

    fn is_op(&self, op: &str) -> bool {
        matches!(self.peek(), Tok::Op(o) if *o == op)
    }

    fn is_kw(&self, kw: &str) -> bool {
        matches!(self.peek(), Tok::Name(n) if n == kw)
    }

    fn eat_op(&mut self, op: &str) -> bool {
        let hit = self.is_op(op);
        if hit {
            self.pos += 1;
        }
        hit
    }

    fn eat_kw(&mut self, kw: &str) -> bool {
        let hit = self.is_kw(kw);
        if hit {
            self.pos += 1;
        }
        hit
    }

    fn expect_op(&mut self, op: &str) -> Result<(), PyErr> {
        if self.eat_op(op) {
            Ok(())
        } else {
            Err(syntax("invalid syntax"))
        }
    }

    fn unsupported(&mut self, what: &str) -> PyErr {
        self.unsupported = true;
        syntax(format!("{what} is not supported"))
    }

    // A comprehension clause after the first element inside brackets.
    fn reject_comprehension(&mut self) -> Result<(), PyErr> {
        let async_for =
            self.is_kw("async") && matches!(self.peek_at(1), Tok::Name(n) if n == "for");
        if self.is_kw("for") || async_for {
            return Err(self.unsupported("comprehension"));
        }
        Ok(())
    }

    // `NAME :=` where a named expression may stand.
    fn reject_walrus(&mut self, target: &N) -> Result<(), PyErr> {
        if self.is_op(":=") && matches!(target.e, Expr::Name(_)) {
            return Err(self.unsupported("':='"));
        }
        Ok(())
    }

    // Wraps a node built from children of depth `child`; past the limit the
    // tree is replaced by a leaf and the parse reports RecursionError at the end.
    fn node(&mut self, e: Expr, child: u32) -> N {
        let d = child + 1;
        if d > MAX_AST_DEPTH {
            self.too_deep = true;
            return leaf(Expr::Constant(PyValue::None));
        }
        N { e, d }
    }

    fn seq(&mut self, items: Vec<N>, make: fn(Vec<Expr>) -> Expr) -> N {
        let d = items.iter().map(|n| n.d).max().unwrap_or(0);
        self.node(make(items.into_iter().map(|n| n.e).collect()), d)
    }

    fn expression(&mut self) -> Result<N, PyErr> {
        let mut pending: Vec<(N, N)> = Vec::new();
        let last = loop {
            if self.is_kw("lambda") {
                return Err(self.unsupported("lambda"));
            }
            let body = self.disjunction()?;
            if !self.eat_kw("if") {
                break body;
            }
            let test = self.disjunction()?;
            if !self.eat_kw("else") {
                return Err(syntax("expected 'else' after 'if' expression"));
            }
            pending.push((body, test));
        };
        let mut acc = last;
        while let Some((body, test)) = pending.pop() {
            let d = body.d.max(test.d).max(acc.d);
            let e = Expr::IfExp {
                test: Box::new(test.e),
                body: Box::new(body.e),
                orelse: Box::new(acc.e),
            };
            acc = self.node(e, d);
        }
        Ok(acc)
    }

    fn bool_chain(&mut self, kw: &str, op: BoolOp) -> Result<N, PyErr> {
        let next = |p: &mut Self| {
            if op == BoolOp::Or {
                p.bool_chain("and", BoolOp::And)
            } else {
                p.inversion()
            }
        };
        let first = next(self)?;
        if !self.is_kw(kw) {
            return Ok(first);
        }
        let mut values = vec![first];
        while self.eat_kw(kw) {
            values.push(next(self)?);
        }
        let d = values.iter().map(|n| n.d).max().unwrap_or(0);
        let e = Expr::BoolOp(op, values.into_iter().map(|n| n.e).collect());
        Ok(self.node(e, d))
    }

    fn disjunction(&mut self) -> Result<N, PyErr> {
        self.bool_chain("or", BoolOp::Or)
    }

    fn inversion(&mut self) -> Result<N, PyErr> {
        let mut nots = 0usize;
        while self.eat_kw("not") {
            nots += 1;
        }
        let mut acc = self.comparison()?;
        for _ in 0..nots {
            let d = acc.d;
            acc = self.node(Expr::UnaryOp(UnaryOp::Not, Box::new(acc.e)), d);
        }
        Ok(acc)
    }

    fn cmp_op(&mut self) -> Option<CmpOp> {
        let (op, width) = match self.peek() {
            Tok::Op("==") => (CmpOp::Eq, 1),
            Tok::Op("!=") => (CmpOp::NotEq, 1),
            Tok::Op("<") => (CmpOp::Lt, 1),
            Tok::Op("<=") => (CmpOp::LtE, 1),
            Tok::Op(">") => (CmpOp::Gt, 1),
            Tok::Op(">=") => (CmpOp::GtE, 1),
            Tok::Name(n) if n == "in" => (CmpOp::In, 1),
            Tok::Name(n) if n == "not" => match self.peek_at(1) {
                Tok::Name(m) if m == "in" => (CmpOp::NotIn, 2),
                _ => return None,
            },
            Tok::Name(n) if n == "is" => match self.peek_at(1) {
                Tok::Name(m) if m == "not" => (CmpOp::IsNot, 2),
                _ => (CmpOp::Is, 1),
            },
            _ => return None,
        };
        self.pos += width;
        Some(op)
    }

    fn comparison(&mut self) -> Result<N, PyErr> {
        let left = self.binary(0)?;
        let mut pairs = Vec::new();
        while let Some(op) = self.cmp_op() {
            pairs.push((op, self.binary(0)?));
        }
        if pairs.is_empty() {
            return Ok(left);
        }
        let d = pairs.iter().map(|(_, n)| n.d).fold(left.d, u32::max);
        let e = Expr::Compare(
            Box::new(left.e),
            pairs.into_iter().map(|(op, n)| (op, n.e)).collect(),
        );
        Ok(self.node(e, d))
    }

    fn binop(&self) -> Option<(usize, BinOp)> {
        let Tok::Op(op) = self.peek() else {
            return None;
        };
        BINARY_LEVELS.iter().enumerate().find_map(|(level, ops)| {
            ops.iter()
                .find(|(text, _)| text == op)
                .map(|(_, b)| (level, *b))
        })
    }

    // Precedence climbing over the left-associative levels `|` (0) to `* @ / // %` (5).
    fn binary(&mut self, min_level: usize) -> Result<N, PyErr> {
        let mut left = self.factor()?;
        while let Some((level, op)) = self.binop() {
            if level < min_level {
                break;
            }
            self.pos += 1;
            let right = self.binary(level + 1)?;
            let d = left.d.max(right.d);
            left = self.node(Expr::BinOp(Box::new(left.e), op, Box::new(right.e)), d);
        }
        Ok(left)
    }

    fn prefix_ops(&mut self) -> Vec<UnaryOp> {
        let mut ops = Vec::new();
        loop {
            let op = match self.peek() {
                Tok::Op("+") => UnaryOp::Pos,
                Tok::Op("-") => UnaryOp::Neg,
                Tok::Op("~") => UnaryOp::Invert,
                _ => return ops,
            };
            self.pos += 1;
            ops.push(op);
        }
    }

    fn wrap_unary(&mut self, ops: Vec<UnaryOp>, mut acc: N) -> N {
        for op in ops.into_iter().rev() {
            let d = acc.d;
            acc = self.node(Expr::UnaryOp(op, Box::new(acc.e)), d);
        }
        acc
    }

    // factor: ('+' | '-' | '~')* power, with power: primary ['**' factor], built without recursion.
    fn factor(&mut self) -> Result<N, PyErr> {
        let mut chain = Vec::new();
        loop {
            let ops = self.prefix_ops();
            let operand = self.primary()?;
            chain.push((ops, operand));
            if !self.eat_op("**") {
                break;
            }
        }
        let mut acc: Option<N> = None;
        while let Some((ops, operand)) = chain.pop() {
            let base = match acc.take() {
                None => operand,
                Some(right) => {
                    let d = operand.d.max(right.d);
                    let e = Expr::BinOp(Box::new(operand.e), BinOp::Pow, Box::new(right.e));
                    self.node(e, d)
                }
            };
            acc = Some(self.wrap_unary(ops, base));
        }
        acc.ok_or_else(|| syntax("invalid syntax"))
    }

    fn primary(&mut self) -> Result<N, PyErr> {
        if self.is_kw("await") {
            return Err(self.unsupported("await"));
        }
        let mut acc = self.atom()?;
        loop {
            if self.eat_op(".") {
                let Tok::Name(attr) = self.bump() else {
                    return Err(syntax("invalid syntax"));
                };
                if KEYWORDS.contains(&attr.as_str()) {
                    return Err(syntax("invalid syntax"));
                }
                let d = acc.d;
                acc = self.node(Expr::Attribute(Box::new(acc.e), attr), d);
            } else if self.eat_op("(") {
                acc = self.call(acc)?;
            } else if self.eat_op("[") {
                let slice = self.slices()?;
                self.expect_op("]")?;
                let d = acc.d.max(slice.d);
                acc = self.node(Expr::Subscript(Box::new(acc.e), Box::new(slice.e)), d);
            } else {
                return Ok(acc);
            }
        }
    }

    fn call(&mut self, func: N) -> Result<N, PyErr> {
        let mut args: Vec<N> = Vec::new();
        let mut keywords: Vec<(Option<String>, N)> = Vec::new();
        let mut seen_keyword = false;
        let mut seen_double_star = false;
        while !self.eat_op(")") {
            if self.eat_op("*") {
                if seen_double_star {
                    return Err(syntax(
                        "iterable argument unpacking follows keyword argument unpacking",
                    ));
                }
                let value = self.expression()?;
                let d = value.d;
                let starred = self.node(Expr::Starred(Box::new(value.e)), d);
                args.push(starred);
            } else if self.eat_op("**") {
                seen_double_star = true;
                let value = self.expression()?;
                keywords.push((None, value));
            } else if let (Tok::Name(name), Tok::Op("=")) = (self.peek(), self.peek_at(1)) {
                if KEYWORDS.contains(&name.as_str()) {
                    return Err(syntax("invalid syntax"));
                }
                let name = name.clone();
                self.pos += 2;
                seen_keyword = true;
                let value = self.expression()?;
                keywords.push((Some(name), value));
            } else {
                let value = self.expression()?;
                self.reject_walrus(&value)?;
                if args.is_empty() && keywords.is_empty() {
                    self.reject_comprehension()?;
                }
                if seen_keyword || seen_double_star {
                    return Err(syntax("positional argument follows keyword argument"));
                }
                args.push(value);
            }
            if !self.eat_op(",") {
                self.expect_op(")")?;
                break;
            }
        }
        let mut d = func.d;
        let args = args
            .into_iter()
            .map(|n| {
                d = d.max(n.d);
                n.e
            })
            .collect();
        let mut kw = Vec::with_capacity(keywords.len());
        for (arg, value) in keywords {
            let node = self.node(value.e, value.d);
            d = d.max(node.d);
            kw.push(Keyword { arg, value: node.e });
        }
        let e = Expr::Call {
            func: Box::new(func.e),
            args,
            keywords: kw,
        };
        Ok(self.node(e, d))
    }

    fn opt_expression(&mut self) -> Result<Option<N>, PyErr> {
        if self.is_op(":") || self.is_op(",") || self.is_op("]") {
            return Ok(None);
        }
        self.expression().map(Some)
    }

    fn slice_item(&mut self) -> Result<(N, bool), PyErr> {
        if self.eat_op("*") {
            let value = self.expression()?;
            let d = value.d;
            return Ok((self.node(Expr::Starred(Box::new(value.e)), d), true));
        }
        let lower = self.opt_expression()?;
        if let Some(target) = &lower {
            self.reject_walrus(target)?;
        }
        if !self.eat_op(":") {
            return lower
                .map(|n| (n, false))
                .ok_or_else(|| syntax("invalid syntax"));
        }
        let upper = self.opt_expression()?;
        let step = if self.eat_op(":") {
            self.opt_expression()?
        } else {
            None
        };
        let d = [&lower, &upper, &step]
            .iter()
            .filter_map(|n| n.as_ref().map(|n| n.d))
            .max()
            .unwrap_or(0);
        let part = |n: Option<N>| n.map(|n| Box::new(n.e));
        let e = Expr::Slice(part(lower), part(upper), part(step));
        Ok((self.node(e, d), false))
    }

    fn slices(&mut self) -> Result<N, PyErr> {
        let (first, starred) = self.slice_item()?;
        if !starred && !self.is_op(",") {
            return Ok(first);
        }
        let mut items = vec![first];
        while self.eat_op(",") {
            if self.is_op("]") {
                break;
            }
            items.push(self.slice_item()?.0);
        }
        Ok(self.seq(items, Expr::Tuple))
    }

    // star_named_expression: '*' bitwise_or | expression
    fn star_item(&mut self) -> Result<(N, bool), PyErr> {
        if self.eat_op("*") {
            let value = self.binary(0)?;
            let d = value.d;
            return Ok((self.node(Expr::Starred(Box::new(value.e)), d), true));
        }
        let value = self.expression()?;
        self.reject_walrus(&value)?;
        Ok((value, false))
    }

    fn star_items(&mut self, first: N, close: &str) -> Result<Vec<N>, PyErr> {
        let mut items = vec![first];
        loop {
            if self.eat_op(close) {
                return Ok(items);
            }
            self.expect_op(",")?;
            if self.eat_op(close) {
                return Ok(items);
            }
            items.push(self.star_item()?.0);
        }
    }

    fn atom(&mut self) -> Result<N, PyErr> {
        let tok = self.bump();
        Ok(match tok {
            Tok::Name(name) => match name.as_str() {
                "None" => leaf(Expr::Constant(PyValue::None)),
                "True" => leaf(Expr::Constant(PyValue::Bool(true))),
                "False" => leaf(Expr::Constant(PyValue::Bool(false))),
                n if KEYWORDS.contains(&n) => return Err(syntax("invalid syntax")),
                _ => leaf(Expr::Name(name)),
            },
            Tok::Int(i) => leaf(Expr::Constant(PyValue::Int(i))),
            Tok::Float(x) => leaf(Expr::Constant(PyValue::Float(x))),
            Tok::Imag(x) => leaf(Expr::Imaginary(x)),
            Tok::Str { .. } | Tok::Bytes(_) => {
                self.pos -= 1;
                leaf(self.strings()?)
            }
            Tok::Op("...") => leaf(Expr::Constant(PyValue::Opaque("ellipsis".to_string()))),
            Tok::Op("(") => return self.paren(),
            Tok::Op("[") => {
                if self.eat_op("]") {
                    return Ok(self.node(Expr::List(Vec::new()), 0));
                }
                let (first, starred) = self.star_item()?;
                if !starred {
                    self.reject_comprehension()?;
                }
                let items = self.star_items(first, "]")?;
                self.seq(items, Expr::List)
            }
            Tok::Op("{") => return self.brace(),
            _ => return Err(syntax("invalid syntax")),
        })
    }

    fn strings(&mut self) -> Result<Expr, PyErr> {
        let mut text = String::new();
        let mut bytes: Vec<u8> = Vec::new();
        let mut kind: Option<(bool, bool)> = None;
        loop {
            match self.peek().clone() {
                Tok::Str { text: t, u } => {
                    match kind {
                        None => kind = Some((false, u)),
                        Some((true, _)) => {
                            return Err(syntax("cannot mix bytes and nonbytes literals"));
                        }
                        Some(_) => {}
                    }
                    text.push_str(&t);
                }
                Tok::Bytes(b) => {
                    match kind {
                        None => kind = Some((true, false)),
                        Some((false, _)) => {
                            return Err(syntax("cannot mix bytes and nonbytes literals"));
                        }
                        Some(_) => {}
                    }
                    bytes.extend_from_slice(&b);
                }
                _ => break,
            }
            self.pos += 1;
        }
        Ok(match kind {
            Some((true, _)) => Expr::Bytes(bytes),
            Some((false, true)) => Expr::UStr(text),
            _ => Expr::Constant(PyValue::Str(text)),
        })
    }

    fn paren(&mut self) -> Result<N, PyErr> {
        if self.eat_op(")") {
            return Ok(self.node(Expr::Tuple(Vec::new()), 0));
        }
        if self.is_kw("yield") {
            return Err(self.unsupported("yield"));
        }
        let (first, starred) = self.star_item()?;
        if !starred {
            self.reject_comprehension()?;
        }
        if self.eat_op(")") {
            if starred {
                return Err(syntax("cannot use starred expression here"));
            }
            return Ok(first);
        }
        if !self.is_op(",") {
            return Err(syntax("invalid syntax"));
        }
        let items = self.star_items(first, ")")?;
        Ok(self.seq(items, Expr::Tuple))
    }

    fn brace(&mut self) -> Result<N, PyErr> {
        if self.eat_op("}") {
            return Ok(self.node(Expr::Dict(Vec::new()), 0));
        }
        if self.eat_op("**") {
            let value = self.binary(0)?;
            return self.dict_items(None, value);
        }
        let (first, starred) = self.star_item()?;
        if !starred && self.eat_op(":") {
            let value = self.expression()?;
            self.reject_comprehension()?;
            return self.dict_items(Some(first), value);
        }
        if !starred {
            self.reject_comprehension()?;
        }
        let items = self.star_items(first, "}")?;
        Ok(self.seq(items, Expr::Set))
    }

    fn dict_items(&mut self, key: Option<N>, value: N) -> Result<N, PyErr> {
        let mut items = vec![(key, value)];
        loop {
            if self.eat_op("}") {
                break;
            }
            self.expect_op(",")?;
            if self.eat_op("}") {
                break;
            }
            if self.eat_op("**") {
                items.push((None, self.binary(0)?));
            } else {
                let key = self.expression()?;
                self.expect_op(":")?;
                items.push((Some(key), self.expression()?));
            }
        }
        let mut d = 0;
        let pairs = items
            .into_iter()
            .map(|(k, v)| {
                d = d.max(v.d).max(k.as_ref().map_or(0, |k| k.d));
                (k.map(|k| k.e), v.e)
            })
            .collect();
        Ok(self.node(Expr::Dict(pairs), d))
    }
}

fn malformed() -> PyErr {
    PyErr::new(PyErrKind::ValueError, "malformed node or string")
}

fn opaque(name: &str) -> PyValue {
    PyValue::Opaque(name.to_string())
}

fn negate_int(i: &PyInt) -> PyInt {
    let s = i.as_str();
    let neg = match s.strip_prefix('-') {
        Some(rest) => rest.to_string(),
        None if i.is_zero() => s.to_string(),
        None => format!("-{s}"),
    };
    PyInt::from_decimal(&neg).unwrap_or_else(|| i.clone())
}

fn convert_num(e: &Expr) -> Result<PyValue, PyErr> {
    match e {
        Expr::Constant(v @ (PyValue::Int(_) | PyValue::Float(_))) => Ok(v.clone()),
        Expr::Imaginary(_) => Ok(opaque("complex")),
        _ => Err(malformed()),
    }
}

fn convert_signed_num(e: &Expr) -> Result<PyValue, PyErr> {
    match e {
        Expr::UnaryOp(op @ (UnaryOp::Pos | UnaryOp::Neg), operand) => {
            let v = convert_num(operand)?;
            Ok(match (op, &v) {
                (UnaryOp::Neg, PyValue::Int(i)) => PyValue::Int(negate_int(i)),
                (UnaryOp::Neg, PyValue::Float(x)) => PyValue::Float(-x),
                _ => v,
            })
        }
        _ => convert_num(e),
    }
}

fn containers_deeper_than(e: &Expr, limit: usize) -> bool {
    let mut stack = vec![(e, 1usize)];
    while let Some((e, d)) = stack.pop() {
        if d > limit {
            return true;
        }
        if matches!(
            e,
            Expr::Tuple(_) | Expr::List(_) | Expr::Set(_) | Expr::Dict(_)
        ) {
            for_each_child(e, &mut |c| stack.push((c, d + 1)));
        }
    }
    false
}

/// `ast.literal_eval(node)`.
pub fn literal_eval_expr(e: &Expr) -> Result<PyValue, PyErr> {
    if containers_deeper_than(e, INLINE_DEPTH) {
        on_worker(|| convert(e))
    } else {
        convert(e)
    }
}

fn convert(e: &Expr) -> Result<PyValue, PyErr> {
    match e {
        Expr::Constant(v) => Ok(v.clone()),
        Expr::UStr(s) => Ok(PyValue::Str(s.clone())),
        Expr::Bytes(_) => Ok(opaque("bytes")),
        Expr::Tuple(elts) => Ok(PyValue::Tuple(
            elts.iter().map(convert).collect::<Result<_, _>>()?,
        )),
        Expr::List(elts) => Ok(PyValue::List(
            elts.iter().map(convert).collect::<Result<_, _>>()?,
        )),
        Expr::Set(elts) => {
            let mut members = PyDict::new();
            for elt in elts {
                members.insert(convert(elt)?, PyValue::None)?;
            }
            Ok(opaque("set"))
        }
        Expr::Call {
            func,
            args,
            keywords,
        } if matches!(&**func, Expr::Name(n) if n == "set")
            && args.is_empty()
            && keywords.is_empty() =>
        {
            Ok(opaque("set"))
        }
        Expr::Dict(items) => {
            let mut dict = PyDict::new();
            for (k, v) in items {
                let key = k.as_ref().ok_or_else(malformed)?;
                let key = convert(key)?;
                let value = convert(v)?;
                dict.insert(key, value)?;
            }
            Ok(PyValue::Dict(dict))
        }
        Expr::BinOp(left, BinOp::Add | BinOp::Sub, right) => {
            let l = convert_signed_num(left)?;
            let r = convert_num(right)?;
            let real = matches!(l, PyValue::Int(_) | PyValue::Float(_));
            if real && r == opaque("complex") {
                Ok(opaque("complex"))
            } else {
                Err(malformed())
            }
        }
        _ => convert_signed_num(e),
    }
}

/// `ast.literal_eval(text)` on a `str`: leading spaces and tabs are stripped first.
pub fn literal_eval(text: &str) -> Result<PyValue, PyErr> {
    literal_eval_expr(&parse_eval(text.trim_start_matches([' ', '\t']))?)
}

const TUPLE: u8 = 2;
const TEST: u8 = 4;
const OR: u8 = 5;
const AND: u8 = 6;
const NOT: u8 = 7;
const CMP: u8 = 8;
const EXPR: u8 = 9;
const BXOR: u8 = 10;
const BAND: u8 = 11;
const SHIFT: u8 = 12;
const ARITH: u8 = 13;
const TERM: u8 = 14;
const FACTOR: u8 = 15;
const POWER: u8 = 16;
const ATOM: u8 = 18;

fn next(p: u8) -> u8 {
    (p + 1).min(ATOM)
}

fn binop_text(op: BinOp) -> (&'static str, u8) {
    match op {
        BinOp::Add => ("+", ARITH),
        BinOp::Sub => ("-", ARITH),
        BinOp::Mult => ("*", TERM),
        BinOp::MatMult => ("@", TERM),
        BinOp::Div => ("/", TERM),
        BinOp::FloorDiv => ("//", TERM),
        BinOp::Mod => ("%", TERM),
        BinOp::Pow => ("**", POWER),
        BinOp::LShift => ("<<", SHIFT),
        BinOp::RShift => (">>", SHIFT),
        BinOp::BitOr => ("|", EXPR),
        BinOp::BitXor => ("^", BXOR),
        BinOp::BitAnd => ("&", BAND),
    }
}

fn cmp_text(op: CmpOp) -> &'static str {
    match op {
        CmpOp::Eq => "==",
        CmpOp::NotEq => "!=",
        CmpOp::Lt => "<",
        CmpOp::LtE => "<=",
        CmpOp::Gt => ">",
        CmpOp::GtE => ">=",
        CmpOp::Is => "is",
        CmpOp::IsNot => "is not",
        CmpOp::In => "in",
        CmpOp::NotIn => "not in",
    }
}

const INFSTR: &str = "1e309";

fn float_text(x: f64) -> String {
    if x.is_nan() {
        format!("({INFSTR}-{INFSTR})")
    } else if x.is_infinite() {
        format!("{}{INFSTR}", if x < 0.0 { "-" } else { "" })
    } else {
        float_repr(x)
    }
}

fn imaginary_text(x: f64) -> String {
    let text = float_text(x);
    let text = text.strip_suffix(".0").unwrap_or(&text);
    format!("{text}j")
}

fn bytes_repr(b: &[u8]) -> String {
    let quote = if b.contains(&b'\'') && !b.contains(&b'"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::with_capacity(b.len() + 3);
    out.push('b');
    out.push(quote);
    for &c in b {
        match c {
            b'\\' => out.push_str("\\\\"),
            b'\t' => out.push_str("\\t"),
            b'\n' => out.push_str("\\n"),
            b'\r' => out.push_str("\\r"),
            c if char::from(c) == quote => {
                out.push('\\');
                out.push(quote);
            }
            c if !(0x20..0x7f).contains(&c) => out.push_str(&format!("\\x{c:02x}")),
            c => out.push(char::from(c)),
        }
    }
    out.push(quote);
    out
}

// Non-ASCII characters `str.isprintable()` rejects (Unicode 16 tables, Python 3.12 uses 15).
fn non_printable_offsets(s: &str) -> Vec<usize> {
    static RE: OnceLock<Option<regex::Regex>> = OnceLock::new();
    let re =
        RE.get_or_init(|| regex::Regex::new(r"[\p{Cc}\p{Cf}\p{Co}\p{Cn}\p{Zl}\p{Zp}\p{Zs}]").ok());
    match re {
        Some(re) => re.find_iter(s).map(|m| m.start()).collect(),
        None => s.char_indices().map(|(i, _)| i).collect(),
    }
}

/// `repr(s)` for a `str`.
pub fn str_repr(s: &str) -> String {
    let quote = if s.contains('\'') && !s.contains('"') {
        '"'
    } else {
        '\''
    };
    let hidden = if s.is_ascii() {
        Vec::new()
    } else {
        non_printable_offsets(s)
    };
    let mut hidden = hidden.into_iter().peekable();
    let mut out = String::with_capacity(s.len() + 2);
    out.push(quote);
    for (i, c) in s.char_indices() {
        while hidden.next_if(|&h| h < i).is_some() {}
        let is_hidden = hidden.next_if_eq(&i).is_some();
        match c {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c if c.is_ascii() => {
                if (' '..'\x7f').contains(&c) {
                    out.push(c);
                } else {
                    out.push_str(&format!("\\x{:02x}", u32::from(c)));
                }
            }
            c if !is_hidden => out.push(c),
            c => {
                let cp = u32::from(c);
                if cp <= 0xff {
                    out.push_str(&format!("\\x{cp:02x}"));
                } else if cp <= 0xffff {
                    out.push_str(&format!("\\u{cp:04x}"));
                } else {
                    out.push_str(&format!("\\U{cp:08x}"));
                }
            }
        }
    }
    out.push(quote);
    out
}

/// `ast.unparse(e)`; `RecursionError` when nodes nest deeper than `MAX_UNPARSE_DEPTH`.
pub fn unparse(e: &Expr) -> Result<String, PyErr> {
    let render = || {
        let mut out = String::new();
        write_expr(&mut out, e, TEST, 0)?;
        Ok(out)
    };
    if nests_deeper_than(e, INLINE_DEPTH) {
        on_worker(render)
    } else {
        render()
    }
}

fn write_constant(out: &mut String, v: &PyValue) -> Result<(), PyErr> {
    match v {
        PyValue::None => out.push_str("None"),
        PyValue::Bool(true) => out.push_str("True"),
        PyValue::Bool(false) => out.push_str("False"),
        PyValue::Int(i) => out.push_str(i.as_str()),
        PyValue::Float(x) => out.push_str(&float_text(*x)),
        PyValue::Str(s) => out.push_str(&str_repr(s)),
        PyValue::Opaque(name) if name == "ellipsis" => out.push_str("..."),
        other => {
            return Err(PyErr::new(
                PyErrKind::ValueError,
                format!("cannot unparse a {} constant", other.type_name()),
            ));
        }
    }
    Ok(())
}

fn write_items(out: &mut String, items: &[Expr], depth: usize) -> Result<(), PyErr> {
    for (k, item) in items.iter().enumerate() {
        if k > 0 {
            out.push_str(", ");
        }
        write_expr(out, item, TEST, depth)?;
    }
    Ok(())
}

// Python's items_view: a single item keeps a trailing comma.
fn write_items_view(out: &mut String, items: &[Expr], depth: usize) -> Result<(), PyErr> {
    write_items(out, items, depth)?;
    if items.len() == 1 {
        out.push(',');
    }
    Ok(())
}

fn check_depth(depth: usize) -> Result<(), PyErr> {
    if depth > MAX_UNPARSE_DEPTH {
        return Err(PyErr::new(
            PyErrKind::RecursionError,
            "maximum recursion depth exceeded",
        ));
    }
    Ok(())
}

fn write_expr(out: &mut String, e: &Expr, prec: u8, depth: usize) -> Result<(), PyErr> {
    check_depth(depth)?;
    let child = depth + 1;
    let open = |out: &mut String, own: u8| {
        let parens = prec > own;
        if parens {
            out.push('(');
        }
        parens
    };
    let close = |out: &mut String, parens: bool| {
        if parens {
            out.push(')');
        }
    };
    match e {
        Expr::Constant(v) => write_constant(out, v)?,
        Expr::UStr(s) => {
            out.push('u');
            out.push_str(&str_repr(s));
        }
        Expr::Bytes(b) => out.push_str(&bytes_repr(b)),
        Expr::Imaginary(x) => out.push_str(&imaginary_text(*x)),
        Expr::Name(id) => out.push_str(id),
        Expr::Attribute(value, attr) => {
            write_expr(out, value, ATOM, child)?;
            if matches!(**value, Expr::Constant(PyValue::Int(_) | PyValue::Bool(_))) {
                out.push(' ');
            }
            out.push('.');
            out.push_str(attr);
        }
        Expr::Call {
            func,
            args,
            keywords,
        } => {
            write_expr(out, func, ATOM, child)?;
            out.push('(');
            write_items(out, args, child)?;
            for (k, kw) in keywords.iter().enumerate() {
                if k > 0 || !args.is_empty() {
                    out.push_str(", ");
                }
                check_depth(child)?;
                match &kw.arg {
                    Some(arg) => {
                        out.push_str(arg);
                        out.push('=');
                    }
                    None => out.push_str("**"),
                }
                write_expr(out, &kw.value, TEST, child + 1)?;
            }
            out.push(')');
        }
        Expr::List(elts) => {
            out.push('[');
            write_items(out, elts, child)?;
            out.push(']');
        }
        Expr::Tuple(elts) => {
            let parens = elts.is_empty() || prec > TUPLE;
            if parens {
                out.push('(');
            }
            write_items_view(out, elts, child)?;
            close(out, parens);
        }
        Expr::Set(elts) => {
            if elts.is_empty() {
                out.push_str("{*()}");
            } else {
                out.push('{');
                write_items(out, elts, child)?;
                out.push('}');
            }
        }
        Expr::Dict(items) => {
            out.push('{');
            for (k, (key, value)) in items.iter().enumerate() {
                if k > 0 {
                    out.push_str(", ");
                }
                match key {
                    None => {
                        out.push_str("**");
                        write_expr(out, value, EXPR, child)?;
                    }
                    Some(key) => {
                        write_expr(out, key, TEST, child)?;
                        out.push_str(": ");
                        write_expr(out, value, TEST, child)?;
                    }
                }
            }
            out.push('}');
        }
        Expr::Starred(value) => {
            out.push('*');
            write_expr(out, value, EXPR, child)?;
        }
        Expr::UnaryOp(op, operand) => {
            let (text, own) = match op {
                UnaryOp::Not => ("not ", NOT),
                UnaryOp::Neg => ("-", FACTOR),
                UnaryOp::Pos => ("+", FACTOR),
                UnaryOp::Invert => ("~", FACTOR),
            };
            let parens = open(out, own);
            out.push_str(text);
            write_expr(out, operand, own, child)?;
            close(out, parens);
        }
        Expr::BinOp(left, op, right) => {
            let (text, own) = binop_text(*op);
            let (lp, rp) = if *op == BinOp::Pow {
                (next(own), own)
            } else {
                (own, next(own))
            };
            let parens = open(out, own);
            write_expr(out, left, lp, child)?;
            out.push(' ');
            out.push_str(text);
            out.push(' ');
            write_expr(out, right, rp, child)?;
            close(out, parens);
        }
        Expr::BoolOp(op, values) => {
            let (text, own) = match op {
                BoolOp::And => (" and ", AND),
                BoolOp::Or => (" or ", OR),
            };
            let parens = open(out, own);
            let mut level = own;
            for (k, value) in values.iter().enumerate() {
                if k > 0 {
                    out.push_str(text);
                }
                level = next(level);
                write_expr(out, value, level, child)?;
            }
            close(out, parens);
        }
        Expr::Compare(left, pairs) => {
            let parens = open(out, CMP);
            write_expr(out, left, next(CMP), child)?;
            for (op, value) in pairs {
                out.push(' ');
                out.push_str(cmp_text(*op));
                out.push(' ');
                write_expr(out, value, next(CMP), child)?;
            }
            close(out, parens);
        }
        Expr::IfExp { test, body, orelse } => {
            let parens = open(out, TEST);
            write_expr(out, body, next(TEST), child)?;
            out.push_str(" if ");
            write_expr(out, test, next(TEST), child)?;
            out.push_str(" else ");
            write_expr(out, orelse, TEST, child)?;
            close(out, parens);
        }
        Expr::Subscript(value, slice) => {
            write_expr(out, value, ATOM, child)?;
            out.push('[');
            match &**slice {
                Expr::Tuple(elts) if !elts.is_empty() => write_items_view(out, elts, child + 1)?,
                other => write_expr(out, other, TEST, child)?,
            }
            out.push(']');
        }
        Expr::Slice(lower, upper, step) => {
            if let Some(lower) = lower {
                write_expr(out, lower, TEST, child)?;
            }
            out.push(':');
            if let Some(upper) = upper {
                write_expr(out, upper, TEST, child)?;
            }
            if let Some(step) = step {
                out.push(':');
                write_expr(out, step, TEST, child)?;
            }
        }
    }
    Ok(())
}
