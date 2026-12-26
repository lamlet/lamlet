//! Immutable runtime values.
//!
//! Values are shared through reference counting. The language has no mutable references, and a recursive
//! lambda refers to itself through its call frame rather than by capturing itself, so value graphs are acyclic
//! and reference counting releases everything without a cycle collector.

use crate::bytecode::Code;
use crate::types::{MuDef, TypeDesc};
use std::any::Any;
use std::fmt;
use std::fmt::Write as _;
use std::rc::Rc;

#[derive(Clone)]
pub enum Value {
    Unit,
    Bool(bool),
    Int(i64),
    /// Finite, with zero normalized to positive zero.
    Float(f64),
    Str(Rc<str>),
    List(List),
    /// Fields sorted by label.
    Record(Rc<Vec<(Rc<str>, Value)>>),
    /// A variant value: its alternative's label and its payload.
    Variant(Rc<(Rc<str>, Value)>),
    Type(Rc<TypeDesc>),
    Closure(Rc<Closure>),
    Builtin(crate::builtins::Builtin),
    /// A label function: `.l`, `.l=`, `#l`, or a record constructor.
    Label(Rc<LabelFn>),
    Native(Rc<NativeFn>),
    Opaque(Rc<OpaqueValue>),
}

impl Drop for Value {
    fn drop(&mut self) {
        // Move the children of unique containers aside and release them from a flat worklist, so a deep
        // chain of variants, records, lists, or closure captures cannot overflow the host stack.
        let mut pending = Vec::new();
        extract_children(self, &mut pending);
        while let Some(mut value) = pending.pop() {
            extract_children(&mut value, &mut pending);
        }
    }
}

/// Empty a uniquely owned container's children into `pending`. A shared container keeps its children;
/// dropping it only decrements the reference count.
fn extract_children(value: &mut Value, pending: &mut Vec<Value>) {
    match value {
        Value::List(list) => {
            let mut tail = list.0.take();
            while let Some(mut rc) = tail {
                if let Some(cons) = Rc::get_mut(&mut rc) {
                    let head = std::mem::replace(&mut cons.head, Value::Unit);
                    if is_container(&head) {
                        pending.push(head);
                    }
                    tail = cons.tail.0.take();
                } else {
                    drop(rc);
                    break;
                }
            }
        }
        Value::Record(fields) => {
            if let Some(fields) = Rc::get_mut(fields) {
                for (_, child) in fields.drain(..) {
                    if is_container(&child) {
                        pending.push(child);
                    }
                }
            }
        }
        Value::Variant(variant) => {
            if let Some((_, child)) = Rc::get_mut(variant) {
                if is_container(child) {
                    pending.push(std::mem::replace(child, Value::Unit));
                }
            }
        }
        Value::Closure(closure) => {
            if let Some(closure) = Rc::get_mut(closure) {
                for capture in closure.captures.drain(..) {
                    if is_container(&capture) {
                        pending.push(capture);
                    }
                }
            }
        }
        _ => {}
    }
}

fn is_container(value: &Value) -> bool {
    matches!(
        value,
        Value::List(_) | Value::Record(_) | Value::Variant(_) | Value::Closure(_)
    )
}

/// Functions determined by labels in the source syntax, or by a `[Type ...]` declaration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LabelFn {
    /// `.l`: read field `l`.
    Get(Rc<str>),
    /// `.l=`: a copy of a record with field `l` replaced.
    Set(Rc<str>),
    /// `#l`: construct alternative `l`.
    Tag(Rc<str>),
    /// `{. l1 e1 ...}`: build a record from arguments given in this (source) label order.
    Record(Vec<Rc<str>>),
    /// `{' e1 ... en}`: build a list of its n arguments (flat, so long literals do not nest).
    List(usize),
    /// A recursive type's roll function: from its structure to the type. The identity on values.
    Roll(Rc<MuDef>),
    /// A recursive type's unroll function: from the type to its structure. The identity on values.
    Unroll(Rc<MuDef>),
    /// A recursive type's constructor: applies it to Type arguments, giving a Type.
    TypeApply(Rc<MuDef>),
}

impl LabelFn {
    pub fn arity(&self) -> usize {
        match self {
            LabelFn::Get(_) | LabelFn::Tag(_) | LabelFn::Roll(_) | LabelFn::Unroll(_) => 1,
            LabelFn::TypeApply(def) => def.params.len(),
            LabelFn::Set(_) => 2,
            LabelFn::Record(ls) => ls.len(),
            LabelFn::List(n) => *n,
        }
    }
}

pub struct Closure {
    pub code: Rc<Code>,
    pub captures: Vec<Value>,
}

/// A native stub value. The implementation is looked up in the executing VM's linked registry.
pub struct NativeFn {
    pub name: String,
    pub api_id: String,
    pub arity: usize,
    /// Per-argument runtime checks. `None` marks a position that contains a native scheme variable; its
    /// type is enforced by the checker and is not reconstructed at run time.
    pub param_checks: Vec<Option<TypeDesc>>,
    pub ret: TypeDesc,
    pub availability: crate::syntax::Availability,
}

/// A native-owned value of a registered opaque type. Dropping the last reference runs `release`.
pub struct OpaqueValue {
    pub type_id: Rc<str>,
    pub data: Box<dyn Any>,
    pub release: Option<Release>,
}

/// A hook run when the last reference to an opaque value is dropped.
pub type Release = Box<dyn Fn(&mut dyn Any)>;

impl Drop for OpaqueValue {
    fn drop(&mut self) {
        if let Some(r) = self.release.take() {
            r(self.data.as_mut());
        }
    }
}

/// Immutable singly linked list.
#[derive(Clone, Default)]
pub struct List(pub Option<Rc<Cons>>);

pub struct Cons {
    pub head: Value,
    pub tail: List,
}

impl Drop for Cons {
    fn drop(&mut self) {
        // Drop long tails iteratively to avoid host stack overflow.
        let mut next = self.tail.0.take();
        while let Some(rc) = next {
            match Rc::try_unwrap(rc) {
                Ok(mut cons) => next = cons.tail.0.take(),
                Err(_) => break,
            }
        }
    }
}

impl List {
    pub fn nil() -> List {
        List(None)
    }
    pub fn cons(head: Value, tail: List) -> List {
        List(Some(Rc::new(Cons { head, tail })))
    }
    pub fn from_vec(items: Vec<Value>) -> List {
        let mut l = List::nil();
        for v in items.into_iter().rev() {
            l = List::cons(v, l);
        }
        l
    }
    pub fn iter(&self) -> ListIter {
        ListIter(self.0.clone())
    }
    pub fn to_vec(&self) -> Vec<Value> {
        self.iter().collect()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_none()
    }
}

pub struct ListIter(Option<Rc<Cons>>);

impl Iterator for ListIter {
    type Item = Value;
    fn next(&mut self) -> Option<Value> {
        let c = self.0.take()?;
        self.0 = c.tail.0.clone();
        Some(c.head.clone())
    }
}

impl Value {
    pub fn str(s: &str) -> Value {
        Value::Str(Rc::from(s))
    }

    /// A record from fields in any order (they are sorted by label).
    pub fn record(mut fields: Vec<(Rc<str>, Value)>) -> Value {
        fields.sort_by(|a, b| a.0.cmp(&b.0));
        Value::Record(Rc::new(fields))
    }

    pub fn variant(label: &str, payload: Value) -> Value {
        Value::Variant(Rc::new((Rc::from(label), payload)))
    }

    /// The value of a record field, if this is a record that has it.
    pub fn field(&self, label: &str) -> Option<&Value> {
        match self {
            Value::Record(fs) => fs.iter().find(|f| &*f.0 == label).map(|f| &f.1),
            _ => None,
        }
    }

    pub fn type_name(&self) -> &'static str {
        match self {
            Value::Unit => "Unit",
            Value::Bool(_) => "Bool",
            Value::Int(_) => "Int",
            Value::Float(_) => "Float",
            Value::Str(_) => "String",
            Value::List(_) => "List",
            Value::Record(_) => "record",
            Value::Variant(_) => "variant",
            Value::Type(_) => "Type",
            Value::Closure(_) | Value::Builtin(_) | Value::Label(_) | Value::Native(_) => "function",
            Value::Opaque(_) => "native value",
        }
    }

    /// Whether this is plain data at its top (not a function or a native value), so equality can compare it.
    pub fn is_data(&self) -> bool {
        !self.is_callable() && !matches!(self, Value::Opaque(_))
    }

    pub fn is_callable(&self) -> bool {
        matches!(self, Value::Closure(_) | Value::Builtin(_) | Value::Label(_) | Value::Native(_))
    }

    /// Structural equality on comparable values (checked before evaluation by the type checker).
    pub fn equal(&self, other: &Value) -> Result<bool, String> {
        let mut work: Vec<(Value, Value)> = vec![(self.clone(), other.clone())];
        while let Some((a, b)) = work.pop() {
            let same = match (&a, &b) {
                (Value::Unit, Value::Unit) => true,
                (Value::Bool(x), Value::Bool(y)) => x == y,
                (Value::Int(x), Value::Int(y)) => x == y,
                (Value::Float(x), Value::Float(y)) => x == y,
                (Value::Str(x), Value::Str(y)) => x == y,
                (Value::Type(x), Value::Type(y)) => x == y,
                (Value::List(x), Value::List(y)) => {
                    let (mut i, mut j) = (x.iter(), y.iter());
                    loop {
                        match (i.next(), j.next()) {
                            (None, None) => break true,
                            (Some(p), Some(q)) => work.push((p, q)),
                            _ => return Ok(false),
                        }
                    }
                }
                (Value::Record(x), Value::Record(y)) => {
                    if x.len() != y.len() || x.iter().zip(y.iter()).any(|(p, q)| p.0 != q.0) {
                        false
                    } else {
                        for (p, q) in x.iter().zip(y.iter()) {
                            work.push((p.1.clone(), q.1.clone()));
                        }
                        true
                    }
                }
                (Value::Variant(x), Value::Variant(y)) => {
                    if x.0 != y.0 {
                        false
                    } else {
                        work.push((x.1.clone(), y.1.clone()));
                        true
                    }
                }
                // Values of one static type always share a representation; two `Data` values need not.
                (x, y) if x.is_data() && y.is_data() => false,
                _ => return Err(format!("equality is not supported between {} and {}", a.type_name(), b.type_name())),
            };
            if !same {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

pub fn num_cmp(a: &Value, b: &Value) -> Result<std::cmp::Ordering, String> {
    use std::cmp::Ordering;
    Ok(match (a, b) {
        (Value::Int(x), Value::Int(y)) => x.cmp(y),
        (Value::Float(x), Value::Float(y)) => x.partial_cmp(y).unwrap_or(Ordering::Equal),
        _ => return Err(format!("cannot compare {} with {}", a.type_name(), b.type_name())),
    })
}

/// Format a Float deterministically: shortest round-trip decimal, always with a fraction or exponent.
pub fn format_float(f: f64) -> String {
    let f = if f == 0.0 { 0.0 } else { f };
    format!("{:?}", f)
}

/// Render a value for display (also the implementation of `K::debugString`).
pub fn display(v: &Value) -> String {
    display_within(v, usize::MAX).expect("unbounded display cannot exceed its limit")
}

/// Render like [`display`], stopping before the output passes `max_bytes`. Values are traversed with an
/// explicit worklist and every append is checked against the budget before it copies.
pub(crate) fn display_within(v: &Value, max_bytes: usize) -> Result<String, String> {
    let mut out = DisplayText { text: String::new(), max_bytes };
    let mut pending = vec![DisplayTask::Value(v.clone())];
    while let Some(task) = pending.pop() {
        match task {
            DisplayTask::Value(value) => match &value {
                Value::Unit => out.push_str("()")?,
                Value::Bool(b) => out.push_str(if *b { "true" } else { "false" })?,
                Value::Int(n) => out.push_str(&n.to_string())?,
                Value::Float(f) => out.push_str(&format_float(*f))?,
                Value::Str(s) => out.push_str_debug(s)?,
                Value::List(l) => {
                    out.push_char('[')?;
                    pending.push(DisplayTask::List { iter: l.iter(), first: true });
                }
                Value::Record(fs) => {
                    out.push_char('{')?;
                    pending.push(DisplayTask::Record { fields: fs.clone(), index: 0 });
                }
                Value::Variant(x) => {
                    out.push_char('#')?;
                    out.push_str(&x.0)?;
                    if !matches!(x.1, Value::Unit) {
                        out.push_char('(')?;
                        pending.push(DisplayTask::Text(")"));
                        pending.push(DisplayTask::Value(x.1.clone()));
                    }
                }
                Value::Type(t) => {
                    if write!(out, "{}", t).is_err() {
                        return Err(out.limit_error());
                    }
                }
                Value::Closure(c) => {
                    out.push_str("<function ")?;
                    out.push_str(&c.code.name)?;
                    out.push_char('>')?;
                }
                Value::Builtin(b) => {
                    out.push_str("<primitive K.")?;
                    out.push_str(b.name())?;
                    out.push_char('>')?;
                }
                Value::Label(l) => match &**l {
                    LabelFn::Get(n) => {
                        out.push_str("<getter .")?;
                        out.push_str(n)?;
                        out.push_char('>')?;
                    }
                    LabelFn::Set(n) => {
                        out.push_str("<setter .")?;
                        out.push_str(n)?;
                        out.push_str("=>")?;
                    }
                    LabelFn::Tag(n) => {
                        out.push_str("<constructor #")?;
                        out.push_str(n)?;
                        out.push_char('>')?;
                    }
                    LabelFn::Record(_) => out.push_str("<record constructor>")?,
                    LabelFn::List(_) => out.push_str("<list constructor>")?,
                    LabelFn::Roll(def) => {
                        out.push_str("<roll ")?;
                        out.push_str(&def.name)?;
                        out.push_char('>')?;
                    }
                    LabelFn::Unroll(def) => {
                        out.push_str("<unroll ")?;
                        out.push_str(&def.name)?;
                        out.push_char('>')?;
                    }
                    LabelFn::TypeApply(def) => {
                        out.push_str("<type constructor ")?;
                        out.push_str(&def.name)?;
                        out.push_char('>')?;
                    }
                },
                Value::Native(n) => {
                    out.push_str("<native ")?;
                    out.push_str(&n.api_id)?;
                    out.push_char('>')?;
                }
                Value::Opaque(o) => {
                    out.push_str("<native value ")?;
                    out.push_str(&o.type_id)?;
                    out.push_char('>')?;
                }
            },
            DisplayTask::Text(text) => out.push_str(text)?,
            DisplayTask::List { mut iter, first } => match iter.next() {
                Some(item) => {
                    if !first {
                        out.push_str(", ")?;
                    }
                    pending.push(DisplayTask::List { iter, first: false });
                    pending.push(DisplayTask::Value(item));
                }
                None => out.push_char(']')?,
            },
            DisplayTask::Record { fields, index } => {
                if let Some((name, child)) = fields.get(index) {
                    let name = name.clone();
                    let child = child.clone();
                    if index > 0 {
                        out.push_str(", ")?;
                    }
                    out.push_str(&name)?;
                    out.push_str(": ")?;
                    pending.push(DisplayTask::Record { fields, index: index + 1 });
                    pending.push(DisplayTask::Value(child));
                } else {
                    out.push_char('}')?;
                }
            }
        }
    }
    Ok(out.text)
}

enum DisplayTask {
    Value(Value),
    Text(&'static str),
    List { iter: ListIter, first: bool },
    Record { fields: Rc<Vec<(Rc<str>, Value)>>, index: usize },
}

struct DisplayText {
    text: String,
    max_bytes: usize,
}

impl DisplayText {
    fn limit_error(&self) -> String {
        format!("debugString output exceeds the {}-byte limit", self.max_bytes)
    }

    fn remaining(&self) -> usize {
        self.max_bytes.saturating_sub(self.text.len())
    }

    fn push_str(&mut self, text: &str) -> Result<(), String> {
        if text.len() > self.remaining() {
            return Err(self.limit_error());
        }
        self.text.push_str(text);
        Ok(())
    }

    fn push_char(&mut self, c: char) -> Result<(), String> {
        if c.len_utf8() > self.remaining() {
            return Err(self.limit_error());
        }
        self.text.push(c);
        Ok(())
    }

    /// The Debug form of a string: a quoted string whose characters are escaped like Rust's Debug,
    /// except that a single quote is left as it is.
    fn push_str_debug(&mut self, text: &str) -> Result<(), String> {
        self.push_char('"')?;
        for c in text.chars() {
            if c == '\'' {
                self.push_char('\'')?;
            } else {
                for escaped in c.escape_debug() {
                    self.push_char(escaped)?;
                }
            }
        }
        self.push_char('"')
    }
}

impl fmt::Write for DisplayText {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        match self.push_str(text) {
            Ok(()) => Ok(()),
            Err(_) => Err(fmt::Error),
        }
    }
}

impl fmt::Debug for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", display(self))
    }
}

/// Approximate allocation size for budget accounting.
pub fn alloc_size(v: &Value) -> usize {
    match v {
        Value::Str(s) => 16 + s.len(),
        Value::List(_) => 48,
        Value::Record(r) => 24 + r.len() * 32,
        Value::Variant(_) => 40,
        Value::Closure(c) => 32 + c.captures.len() * 16,
        _ => 16,
    }
}
