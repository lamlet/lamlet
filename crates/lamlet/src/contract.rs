//! Inferred host contracts and structural validation.
//!
//! A contract is derived from the checker's inference types at the end of a check. It is a self-contained
//! description: variable constraints live on explicit binders, not in the checker's mutable type context.
//! It deliberately does not extend [`TypeDesc`], which remains the ground runtime and
//! compile-time type representation.

#![allow(clippy::result_large_err)]

use crate::source::{Location, SourceMap};
use crate::types::*;
use crate::value::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::rc::Rc;
use std::sync::Arc;

/// The kind of a variable in a contract scheme.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ContractVarKind {
    /// A variable the caller instantiates.
    Forall,
    /// An externally supplied host input. Present for the representation; input declarations are a later step.
    Input(String),
}

/// Constraints on a type variable, in the same spirit as the checker's `Cons` but detached from the checker.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Constraints {
    pub num: bool,
    pub eq: bool,
    pub ord: bool,
    pub scalar: bool,
    /// Required record fields. A variable with fields is an open record: extra fields are accepted.
    pub fields: Vec<(String, ContractType)>,
    /// Required variant alternatives. Unless a case relation closes the variable, extra alternatives are
    /// accepted as well.
    pub alts: Vec<(String, ContractType)>,
    /// The variable is a variant eliminated by handler records. These relations also close its alternatives
    /// when all handler records are known.
    pub cases: Vec<CaseConstraint>,
    /// The variable is a handler record eliminating variants.
    pub handles: Vec<CaseConstraint>,
    /// Where each required field came from in the source, when that is known.
    pub field_origins: BTreeMap<String, Location>,
}

impl Constraints {
    pub fn is_empty(&self) -> bool {
        !self.num
            && !self.eq
            && !self.ord
            && !self.scalar
            && self.fields.is_empty()
            && self.alts.is_empty()
            && self.cases.is_empty()
            && self.handles.is_empty()
    }
}

/// One direction of a case relation between a variant and its handler record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaseConstraint {
    pub other: ContractType,
    pub result: ContractType,
    pub effect: Effect,
    pub partial: bool,
}

/// The capabilities a function value may require. Contract extraction records the atoms resolved at check
/// time; it does not preserve an effect variable for a higher-order function parameter.
#[derive(Clone, Copy, Debug, Default, Hash, PartialEq, Eq)]
pub struct Effect {
    pub static_: bool,
    pub runtime: bool,
}

/// One shared recursive type definition, with the resolved effects of the functions in its body frozen into
/// the body. Uses of the same definition with the same resolved effects share this value; differing effect
/// instantiations get separate definitions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContractMu {
    pub name: String,
    pub params: Vec<String>,
    pub body: ContractType,
}

impl Effect {
    fn from_atoms(atoms: u8) -> Effect {
        Effect { static_: atoms & EFF_STATIC != 0, runtime: atoms & EFF_RUNTIME != 0 }
    }
}

impl fmt::Display for Effect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (self.static_, self.runtime) {
            (false, false) => Ok(()),
            (true, false) => write!(f, " !Static"),
            (false, true) => write!(f, " !Runtime"),
            (true, true) => write!(f, " !Static+Runtime"),
        }
    }
}

/// A type variable in a contract scheme.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContractVar {
    pub kind: ContractVarKind,
    pub constraints: Constraints,
}

/// A contract type. Variables refer to entries in [`TypeScheme::vars`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ContractType {
    Var(usize),
    Unit,
    Bool,
    Int,
    Float,
    String,
    Type,
    Data,
    List(Box<ContractType>),
    Fn { params: Vec<ContractType>, ret: Box<ContractType>, effect: Effect },
    Record(Vec<(String, ContractType)>),
    Variant(Vec<(String, ContractType)>),
    Opaque(String),
    /// A use of a recursive type definition. The definition is shared between all uses that resolved to the
    /// same effects.
    Mu { def: Arc<ContractMu>, args: Vec<ContractType> },
    /// Inside a recursive type's body only: 0 is the type itself, `i` its `i`-th parameter.
    Bound(usize),
}

/// A closed, context-free type scheme.
///
/// Equality is syntactic: it compares variable indices, constraint lists (including source origins), and
/// recursive type names. It is not an alpha-equivalence or candidate compatibility test. Effect information
/// snapshots the capabilities resolved at check time; effect variables of higher-order functions are not
/// represented.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypeScheme {
    vars: Vec<ContractVar>,
    ty: ContractType,
}

impl TypeScheme {
    /// The variable binders, in stable order.
    pub fn vars(&self) -> &[ContractVar] {
        &self.vars
    }

    /// The type expression.
    pub fn ty(&self) -> &ContractType {
        &self.ty
    }

    /// Derive a scheme from a checked type. Currently every free variable is quantified. Input declarations
    /// will introduce a second binder kind.
    pub(crate) fn from_ty(tcx: &TypeCtx, sources: &SourceMap, ty: &Ty, mu: &mut MuConverter) -> TypeScheme {
        let mut builder = Builder { tcx, sources, mu, ids: Vec::new(), index: HashMap::new(), visited: HashSet::new() };
        builder.collect(ty);
        let mut vars = Vec::with_capacity(builder.ids.len());
        for id in builder.ids.clone() {
            vars.push(ContractVar { kind: ContractVarKind::Forall, constraints: builder.build_cons(id, tcx.var_cons(id)) });
        }
        let ty = builder.build(ty);
        TypeScheme { vars, ty }
    }

    fn type_text(&self, ty: &ContractType) -> String {
        let mut out = String::new();
        let _ = write_type(&mut out, ty);
        out
    }

    /// Validate a value against the scheme's full type.
    pub fn validate_value(&self, value: &Value) -> Result<(), ValidationError> {
        self.validate_at_root(&self.ty, value, "value", 1)
    }

    fn validate_at_root(&self, ty: &ContractType, value: &Value, path: &str, depth: usize) -> Result<(), ValidationError> {
        let mut active = Vec::new();
        self.validate_at(ty, value, path, depth, &mut active)
    }

    fn validate_at(
        &self,
        ty: &ContractType,
        value: &Value,
        path: &str,
        depth: usize,
        active: &mut Vec<(Arc<ContractMu>, Vec<ContractType>)>,
    ) -> Result<(), ValidationError> {
        if depth > MAX_TYPE_DEPTH {
            return Err(self.error(path, self.type_text(ty), "a value", "contract validation depth exceeded"));
        }
        match ty {
            ContractType::Var(i) => self.validate_var(*i, value, path, depth),
            ContractType::Unit => self.expect_unit(value, path, ty),
            ContractType::Bool => self.expect_bool(value, path, ty),
            ContractType::Int => self.expect_int(value, path, ty),
            ContractType::Float => self.expect_float(value, path, ty),
            ContractType::String => self.expect_string(value, path, ty),
            ContractType::Type => match value {
                Value::Type(_) => Ok(()),
                _ => Err(self.error(path, self.type_text(ty), value.type_name(), "")),
            },
            ContractType::Data => match plain_data(value, depth) {
                Ok(()) => Ok(()),
                Err(message) => Err(self.error(path, "plain data", value.type_name(), message)),
            },
            ContractType::List(elem) => match value {
                Value::List(list) => {
                    for (i, item) in list.iter().enumerate() {
                        let child = format!("{}[{}]", path, i);
                        self.validate_at_root(elem, &item, &child, depth + 1)?;
                    }
                    Ok(())
                }
                _ => Err(self.error(path, self.type_text(ty), value.type_name(), "")),
            },
            ContractType::Fn { .. } => {
                if value.is_callable() {
                    Ok(())
                } else {
                    Err(self.error(path, self.type_text(ty), value.type_name(), "the value must be callable"))
                }
            }
            ContractType::Record(expected) => match value {
                Value::Record(actual) => {
                    let mut missing: Option<(&str, &ContractType)> = None;
                    for (name, ty) in expected {
                        if !actual.iter().any(|(actual_name, _)| actual_name.as_ref() == name.as_str()) {
                            missing = Some((name, ty));
                            break;
                        }
                    }
                    if let Some((name, field_ty)) = missing {
                        return Err(self.error(
                            &record_field_path(path, name),
                            self.type_text(field_ty),
                            "missing",
                            format!("record type `{}` requires field `{}`", self.type_text(ty), name),
                        ));
                    }
                    for (name, _) in actual.iter() {
                        if !expected.iter().any(|(expected_name, _)| expected_name.as_str() == name.as_ref()) {
                            return Err(self.error(
                                &record_field_path(path, name),
                                "no field",
                                "field present",
                                format!("closed record type `{}` has no field `{}`", self.type_text(ty), name),
                            ));
                        }
                    }
                    for (name, field_ty) in expected {
                        let actual_value = actual.iter().find(|(actual_name, _)| actual_name.as_ref() == name.as_str()).expect("field presence checked above");
                        self.validate_at_root(field_ty, &actual_value.1, &record_field_path(path, name), depth + 1)?;
                    }
                    Ok(())
                }
                _ => Err(self.error(path, self.type_text(ty), value.type_name(), "")),
            },
            ContractType::Variant(expected) => match value {
                Value::Variant(actual) => match expected.iter().find(|(name, _)| name == &*actual.0) {
                    Some((_, payload_ty)) => {
                        self.validate_at_root(payload_ty, &actual.1, &format!("{}#{}", path, actual.0), depth + 1)
                    }
                    None => Err(self.error(
                        path,
                        self.type_text(ty),
                        format!("#{}", actual.0),
                        format!("variant type `{}` has no alternative `#{}`", self.type_text(ty), actual.0),
                    )),
                },
                _ => Err(self.error(path, self.type_text(ty), value.type_name(), "")),
            },
            ContractType::Opaque(id) => match value {
                Value::Opaque(v) if v.type_id.as_ref() == id.as_str() => Ok(()),
                _ => Err(self.error(path, self.type_text(ty), value.type_name(), "")),
            },
            ContractType::Mu { def, args } => {
                let repeated = active
                    .iter()
                    .any(|(active_def, active_args)| Arc::ptr_eq(active_def, def) && active_args.as_slice() == args.as_slice());
                if repeated {
                    return Err(self.error(
                        path,
                        self.type_text(ty),
                        value.type_name(),
                        format!("recursive type `{}` unfolds without consuming a value", def.name),
                    ));
                }
                if active.len() >= MAX_TYPE_DEPTH {
                    return Err(self.error(
                        path,
                        self.type_text(ty),
                        value.type_name(),
                        "recursive type unfolding exceeds the contract validation limit",
                    ));
                }
                active.push((def.clone(), args.clone()));
                let unfolded = unfold_mu(def, args);
                let result = self.validate_at(&unfolded, value, path, depth, active);
                active.pop();
                result
            }
            ContractType::Bound(i) => Err(self.error(path, format!("a value of parameter {}", i), "a recursive type binder outside its type", "contract has an unbound recursive type reference")),
        }
    }

    fn validate_var(&self, i: usize, value: &Value, path: &str, depth: usize) -> Result<(), ValidationError> {
        let Some(var) = self.vars.get(i) else {
            return Err(self.error(path, "a valid contract type", "an invalid contract", "type variable index out of range"));
        };
        let c = &var.constraints;
        if c.num && !matches!(value, Value::Int(_)) && !matches!(value, Value::Float(f) if valid_float(*f)) {
            return Err(self.error(
                path,
                "Num",
                value.type_name(),
                "a Float must be finite and normalized to positive zero",
            ));
        }
        if c.ord
            && !matches!(value, Value::Str(_))
            && !matches!(value, Value::Int(_))
            && !matches!(value, Value::Float(f) if valid_float(*f))
        {
            return Err(self.error(
                path,
                "Ord",
                value.type_name(),
                "the value must be an Int, finite Float, or String",
            ));
        }
        if c.scalar
            && !matches!(value, Value::Str(_) | Value::Bool(_) | Value::Unit)
            && !matches!(value, Value::Int(_))
            && !matches!(value, Value::Float(f) if valid_float(*f))
        {
            return Err(self.error(
                path,
                "Scalar",
                value.type_name(),
                "the value must be an Int, finite Float, String, Bool, or Unit",
            ));
        }
        if c.eq {
            if let Err(message) = supports_equality(value, depth) {
                return Err(self.error(path, "Eq", value.type_name(), message));
            }
        }

        if !c.fields.is_empty() {
            match value {
                Value::Record(actual) => {
                    for (name, field_ty) in &c.fields {
                        let Some((_, actual_value)) = actual.iter().find(|(actual_name, _)| actual_name.as_ref() == name.as_str()) else {
                            let mut error = self.error(
                                &record_field_path(path, name),
                                self.type_text(field_ty),
                                "missing",
                                format!("the input requires field `{}`", name),
                            );
                            error.required_by = c.field_origins.get(name).cloned();
                            return Err(error);
                        };
                        if let Err(mut error) = self.validate_at_root(field_ty, actual_value, &record_field_path(path, name), depth + 1) {
                            if error.required_by.is_none() {
                                error.required_by = c.field_origins.get(name).cloned();
                            }
                            return Err(error);
                        }
                    }
                }
                _ => {
                    let mut error = self.error(
                        path,
                        "a record with the required fields",
                        value.type_name(),
                        format!("the value must be a record with the required fields ({})", field_list(&c.fields)),
                    );
                    error.required_by = c.field_origins.values().next().cloned();
                    return Err(error);
                }
            }
        }

        let variant_constraints = !c.alts.is_empty() || !c.cases.is_empty();
        if variant_constraints {
            let shape = self.variant_shape(i);
            match value {
                Value::Variant(actual) => {
                    match shape.alts.iter().find(|(name, _)| name == &*actual.0) {
                        Some((_, payload_ty)) => {
                            self.validate_at_root(payload_ty, &actual.1, &format!("{}#{}", path, actual.0), depth + 1)?;
                        }
                        None if shape.closed => {
                            return Err(self.error(
                                path,
                                self.variant_description(&shape),
                                format!("#{}", actual.0),
                                format!("the variant has no alternative `#{}`", actual.0),
                            ));
                        }
                        None => {}
                    }
                }
                _ => {
                    return Err(self.error(
                        path,
                        self.variant_description(&shape),
                        value.type_name(),
                        "the value must be a variant with the handled alternatives",
                    ))
                }
            }
        } else if !c.handles.is_empty() {
            match value {
                Value::Record(actual) => {
                    for case in &c.handles {
                        let Some(expected) = self.closed_variant_alternatives(&case.other) else {
                            continue;
                        };
                        if !case.partial {
                            for alt in &expected {
                                if !actual.iter().any(|(name, _)| name.as_ref() == alt.as_str()) {
                                    return Err(self.error(
                                        &record_field_path(path, alt),
                                        "a handler function",
                                        "missing",
                                        format!("no handler for alternative `#{}`", alt),
                                    ));
                                }
                            }
                        }
                        for (name, _) in actual.iter() {
                            if !expected.iter().any(|alt| alt.as_str() == name.as_ref()) {
                                return Err(self.error(
                                    &record_field_path(path, name),
                                    "no handler for that alternative",
                                    "field present",
                                    format!("the variant has no alternative `#{}`", name),
                                ));
                            }
                        }
                    }
                    for (name, handler) in actual.iter() {
                        if !handler.is_callable() {
                            return Err(self.error(
                                &record_field_path(path, name),
                                "a handler function",
                                handler.type_name(),
                                format!("handler `{}` must be callable", name),
                            ));
                        }
                    }
                }
                _ => {
                    return Err(self.error(
                        path,
                        "a record of handlers",
                        value.type_name(),
                        "the value must be a record whose fields are handlers",
                    ))
                }
            }
        }
        Ok(())
    }

    /// The known alternatives of a closed variant, used to check a handler record's coverage. An open variant
    /// variable has no required handler labels.
    fn closed_variant_alternatives(&self, ty: &ContractType) -> Option<Vec<String>> {
        match ty {
            ContractType::Variant(alts) => Some(alts.iter().map(|(name, _)| name.clone()).collect()),
            ContractType::Var(i) => {
                let shape = self.variant_shape(*i);
                if shape.closed {
                    Some(shape.alts.into_iter().map(|(name, _)| name).collect())
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    fn variant_shape(&self, i: usize) -> VariantShape {
        let Some(var) = self.vars.get(i) else {
            return VariantShape { alts: Vec::new(), closed: false };
        };
        let mut alts = var.constraints.alts.clone();
        if var.constraints.cases.is_empty() {
            return VariantShape { alts, closed: false };
        }
        let mut closed = true;
        for case in &var.constraints.cases {
            if case.partial {
                closed = false;
            }
            match self.handler_fields(&case.other) {
                Some((fields, exhaustive)) => {
                    if !exhaustive {
                        closed = false;
                    }
                    for (label, handler) in fields {
                        let payload = match handler {
                            ContractType::Fn { params, .. } if params.len() == 1 => params[0].clone(),
                            _ => {
                                closed = false;
                                continue;
                            }
                        };
                        if !alts.iter().any(|(existing, _)| existing == &label) {
                            alts.push((label, payload));
                        }
                    }
                }
                None => closed = false,
            }
        }
        alts.sort_by(|a, b| a.0.cmp(&b.0));
        VariantShape { alts, closed }
    }

    /// Known fields of a handler record, and whether that field set is exhaustive. Only a closed record is
    /// exhaustive; a variable with field constraints is an open record and may carry further handlers.
    fn handler_fields(&self, ty: &ContractType) -> Option<(Vec<(String, ContractType)>, bool)> {
        match ty {
            ContractType::Record(fields) => Some((fields.clone(), true)),
            ContractType::Var(i) => {
                let fields = self.vars.get(*i)?.constraints.fields.clone();
                if fields.is_empty() {
                    None
                } else {
                    Some((fields, false))
                }
            }
            _ => None,
        }
    }

    fn variant_description(&self, shape: &VariantShape) -> String {
        if shape.alts.is_empty() {
            return if shape.closed { "Never".into() } else { "a variant".into() };
        }
        let mut out = String::from("<");
        for (i, (name, ty)) in shape.alts.iter().enumerate() {
            if i > 0 {
                out.push_str(", ");
            }
            out.push_str(name);
            out.push_str(": ");
            out.push_str(&self.type_text(ty));
        }
        out.push('>');
        if !shape.closed {
            out.push_str(" (open)");
        }
        out
    }

    fn expect_unit(&self, value: &Value, path: &str, ty: &ContractType) -> Result<(), ValidationError> {
        match value {
            Value::Unit => Ok(()),
            _ => Err(self.error(path, self.type_text(ty), value.type_name(), "")),
        }
    }

    fn expect_bool(&self, value: &Value, path: &str, ty: &ContractType) -> Result<(), ValidationError> {
        match value {
            Value::Bool(_) => Ok(()),
            _ => Err(self.error(path, self.type_text(ty), value.type_name(), "")),
        }
    }

    fn expect_int(&self, value: &Value, path: &str, ty: &ContractType) -> Result<(), ValidationError> {
        match value {
            Value::Int(_) => Ok(()),
            _ => Err(self.error(path, self.type_text(ty), value.type_name(), "")),
        }
    }

    fn expect_float(&self, value: &Value, path: &str, ty: &ContractType) -> Result<(), ValidationError> {
        match value {
            Value::Float(f) if valid_float(*f) => Ok(()),
            Value::Float(_) => Err(self.error(
                path,
                self.type_text(ty),
                value.type_name(),
                "a Float must be finite and normalized to positive zero",
            )),
            _ => Err(self.error(path, self.type_text(ty), value.type_name(), "")),
        }
    }

    fn expect_string(&self, value: &Value, path: &str, ty: &ContractType) -> Result<(), ValidationError> {
        match value {
            Value::Str(_) => Ok(()),
            _ => Err(self.error(path, self.type_text(ty), value.type_name(), "")),
        }
    }

    fn error(&self, path: &str, expected: impl Into<String>, received: impl Into<String>, message: impl Into<String>) -> ValidationError {
        let message = message.into();
        ValidationError {
            path: path.to_string(),
            expected: expected.into(),
            received: received.into(),
            message: if message.is_empty() { None } else { Some(message) },
            required_by: None,
        }
    }
}

impl fmt::Display for TypeScheme {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write_scheme(f, self)
    }
}

struct VariantShape {
    alts: Vec<(String, ContractType)>,
    closed: bool,
}

fn valid_float(f: f64) -> bool {
    f.is_finite() && !(f == 0.0 && f.is_sign_negative())
}

/// Whether a runtime value can be compared by Lamlet's structural equality. Functions and native values are
/// not comparable at any depth, and Floats must satisfy the runtime's finite/zero-normalization invariant.
/// The walk also enforces the documented host-value nesting limit.
fn supports_equality(value: &Value, depth: usize) -> Result<(), &'static str> {
    let mut work = vec![(value.clone(), depth)];
    while let Some((value, depth)) = work.pop() {
        if depth > MAX_TYPE_DEPTH {
            return Err("the value is nested deeper than the contract validation limit");
        }
        match &value {
            Value::Float(f) if !valid_float(*f) => return Err("the value does not support equality"),
            Value::Closure(_) | Value::Builtin(_) | Value::Label(_) | Value::Native(_) | Value::Opaque(_) => {
                return Err("the value does not support equality")
            }
            Value::List(list) => work.extend(list.iter().map(|value| (value, depth + 1))),
            Value::Record(fields) => work.extend(fields.iter().map(|(_, value)| (value.clone(), depth + 1))),
            Value::Variant(variant) => work.push((variant.1.clone(), depth + 1)),
            _ => {}
        }
    }
    Ok(())
}

/// Whether a runtime value is plain host data, within the documented value-nesting limit.
fn plain_data(value: &Value, depth: usize) -> Result<(), &'static str> {
    let mut work = vec![(value.clone(), depth)];
    while let Some((value, depth)) = work.pop() {
        if depth > MAX_TYPE_DEPTH {
            return Err("the value is nested deeper than the contract validation limit");
        }
        if !value.is_data() {
            return Err("type-erased data cannot contain functions or native values");
        }
        match &value {
            Value::Float(f) if !f.is_finite() => return Err("type-erased data cannot contain non-finite Floats"),
            Value::List(list) => work.extend(list.iter().map(|value| (value, depth + 1))),
            Value::Record(fields) => work.extend(fields.iter().map(|(_, value)| (value.clone(), depth + 1))),
            Value::Variant(variant) => work.push((variant.1.clone(), depth + 1)),
            _ => {}
        }
    }
    Ok(())
}

fn field_list(fields: &[(String, ContractType)]) -> String {
    fields.iter().map(|(name, _)| format!(".{name}")).collect::<Vec<_>>().join(", ")
}

fn record_field_path(path: &str, field: &str) -> String {
    format!("{}.{}", path, field)
}

fn var_name(i: usize) -> String {
    let letter = (b'a' + (i % 26) as u8) as char;
    if i < 26 {
        letter.to_string()
    } else {
        format!("{}{}", letter, i / 26)
    }
}

fn write_scheme(f: &mut fmt::Formatter<'_>, scheme: &TypeScheme) -> fmt::Result {
    let names: Vec<String> = (0..scheme.vars.len()).map(var_name).collect();
    let clauses = scheme.constraint_clauses();
    if !names.is_empty() {
        write!(f, "forall {}.", names.join(" "))?;
    }
    if !clauses.is_empty() {
        write!(f, " {} =>", clauses.join(", "))?;
    }
    if !names.is_empty() || !clauses.is_empty() {
        write!(f, " ")?;
    }
    write_type(f, &scheme.ty)
}

impl TypeScheme {
    fn constraint_clauses(&self) -> Vec<String> {
        let mut clauses = Vec::new();
        for (i, var) in self.vars.iter().enumerate() {
            let name = var_name(i);
            let c = &var.constraints;
            for (flag, label) in [(c.num, "Num"), (c.ord, "Ord"), (c.eq, "Eq"), (c.scalar, "Scalar")] {
                if flag {
                    clauses.push(format!("{} : {}", name, label));
                }
            }
            for (label, ty) in &c.fields {
                clauses.push(format!("{} has .{} : {}", name, label, self.type_text(ty)));
            }
            for (label, ty) in &c.alts {
                clauses.push(format!("{} has #{} : {}", name, label, self.type_text(ty)));
            }
            if !c.cases.is_empty() || !c.handles.is_empty() {
                clauses.push(format!("{} is matched", name));
            }
        }
        clauses
    }
}

fn write_type<W: fmt::Write>(f: &mut W, ty: &ContractType) -> fmt::Result {
    match ty {
        ContractType::Var(i) => write!(f, "{}", var_name(*i)),
        ContractType::Unit => write!(f, "Unit"),
        ContractType::Bool => write!(f, "Bool"),
        ContractType::Int => write!(f, "Int"),
        ContractType::Float => write!(f, "Float"),
        ContractType::String => write!(f, "String"),
        ContractType::Type => write!(f, "Type"),
        ContractType::Data => write!(f, "Data"),
        ContractType::List(elem) => {
            write!(f, "List(")?;
            write_type(f, elem)?;
            write!(f, ")")
        }
        ContractType::Fn { params, ret, effect } => {
            write!(f, "Fn([")?;
            for (i, p) in params.iter().enumerate() {
                if i > 0 {
                    write!(f, ", ")?;
                }
                write_type(f, p)?;
            }
            write!(f, "], ")?;
            write_type(f, ret)?;
            write!(f, ")")?;
            write!(f, "{}", effect)
        }
        ContractType::Record(fields) => {
            write!(f, "{{")?;
            for (i, (name, field_ty)) in fields.iter().enumerate() {
                if i > 0 {
                    write!(f, ", ")?;
                }
                write!(f, "{}: ", name)?;
                write_type(f, field_ty)?;
            }
            write!(f, "}}")
        }
        ContractType::Variant(alts) if alts.is_empty() => write!(f, "Never"),
        ContractType::Variant(alts) => {
            write!(f, "<")?;
            for (i, (name, alt_ty)) in alts.iter().enumerate() {
                if i > 0 {
                    write!(f, ", ")?;
                }
                write!(f, "{}: ", name)?;
                write_type(f, alt_ty)?;
            }
            write!(f, ">")
        }
        ContractType::Opaque(id) => write!(f, "Native({:?})", id),
        ContractType::Mu { def, args } => {
            write!(f, "{}", def.name)?;
            if !args.is_empty() {
                write!(f, "(")?;
                for (i, arg) in args.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write_type(f, arg)?;
                }
                write!(f, ")")?;
            }
            Ok(())
        }
        ContractType::Bound(i) => write!(f, "<bound {}>", i),
    }
}

/// A structural validation failure, with the failing position in the supplied value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValidationError {
    pub path: String,
    pub expected: String,
    pub received: String,
    pub message: Option<String>,
    /// The label access that introduced the failed field requirement, when that requirement was still carried
    /// by an inferred variable. Closed record types produced by resolution or ascription have no separate
    /// origin.
    pub required_by: Option<Location>,
}

impl fmt::Display for ValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.path)?;
        if let Some(message) = &self.message {
            write!(f, "\n  {}", message)?;
        }
        write!(f, "\n  Expected {}\n  Received {}", self.expected, self.received)?;
        if let Some(location) = &self.required_by {
            write!(f, "\n  Required by {}", location)?;
        }
        Ok(())
    }
}

impl std::error::Error for ValidationError {}

/// An inferred contract for a top-level binding.
///
/// Equality is syntactic and includes the binding name, doc string, variable naming, and provenance.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostContract {
    name: String,
    scheme: TypeScheme,
    doc: Option<String>,
}

impl HostContract {
    pub(crate) fn new(name: String, scheme: TypeScheme, doc: Option<String>) -> HostContract {
        HostContract { name, scheme, doc }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn scheme(&self) -> &TypeScheme {
        &self.scheme
    }

    pub fn doc(&self) -> Option<&str> {
        self.doc.as_deref()
    }

    /// Validate one value. For a one-argument function this validates its argument; otherwise it validates a
    /// value of the binding's own type. Use [`HostContract::validate_args`] for other function arities.
    pub fn validate(&self, value: &Value) -> Result<(), ValidationError> {
        match &self.scheme.ty {
            ContractType::Fn { params, .. } if params.len() == 1 => self.scheme.validate_at_root(&params[0], value, "value", 1),
            ContractType::Fn { params, .. } => Err(ValidationError {
                path: "value".into(),
                expected: format!("{} argument{}", params.len(), if params.len() == 1 { "" } else { "s" }),
                received: "one supplied value".into(),
                message: Some(format!("this contract is a function of {} arguments; use validate_args", params.len())),
                required_by: None,
            }),
            _ => self.scheme.validate_at_root(&self.scheme.ty, value, "value", 1),
        }
    }

    /// Validate a call's arguments against a function contract.
    pub fn validate_args(&self, args: &[Value]) -> Result<(), ValidationError> {
        let ContractType::Fn { params, .. } = &self.scheme.ty else {
            return Err(ValidationError {
                path: "value".into(),
                expected: "a function contract".into(),
                received: "a non-function contract".into(),
                message: Some("validate_args needs a function contract; use validate for a plain value".into()),
                required_by: None,
            });
        };
        if args.len() != params.len() {
            return Err(ValidationError {
                path: "arguments".into(),
                expected: format!("{} argument{}", params.len(), if params.len() == 1 { "" } else { "s" }),
                received: format!("{} argument{}", args.len(), if args.len() == 1 { "" } else { "s" }),
                message: Some("the number of arguments does not match the contract".into()),
                required_by: None,
            });
        }
        for (i, (param, arg)) in params.iter().zip(args).enumerate() {
            let path = if params.len() == 1 { "value".to_string() } else { format!("argument[{}]", i) };
            self.scheme.validate_at_root(param, arg, &path, 1)?;
        }
        Ok(())
    }

    /// Validate a value against the binding's full type (not as a function argument).
    pub fn validate_value(&self, value: &Value) -> Result<(), ValidationError> {
        self.scheme.validate_at_root(&self.scheme.ty, value, "value", 1)
    }
}

impl fmt::Display for HostContract {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} : {}", self.name, self.scheme)
    }
}

/// Unfold a recursive type once, substituting its self reference and parameters.
fn unfold_mu(def: &Arc<ContractMu>, args: &[ContractType]) -> ContractType {
    let self_type = ContractType::Mu { def: def.clone(), args: args.to_vec() };
    let mut subst = Vec::with_capacity(args.len() + 1);
    subst.push(self_type);
    subst.extend(args.iter().cloned());
    substitute_bound(&def.body, &subst)
}

fn substitute_bound(ty: &ContractType, subst: &[ContractType]) -> ContractType {
    match ty {
        ContractType::Bound(i) => subst.get(*i).cloned().unwrap_or(ContractType::Data),
        ContractType::Var(i) => ContractType::Var(*i),
        ContractType::Unit => ContractType::Unit,
        ContractType::Bool => ContractType::Bool,
        ContractType::Int => ContractType::Int,
        ContractType::Float => ContractType::Float,
        ContractType::String => ContractType::String,
        ContractType::Type => ContractType::Type,
        ContractType::Data => ContractType::Data,
        ContractType::List(e) => ContractType::List(Box::new(substitute_bound(e, subst))),
        ContractType::Fn { params, ret, effect } => ContractType::Fn {
            params: params.iter().map(|p| substitute_bound(p, subst)).collect(),
            ret: Box::new(substitute_bound(ret, subst)),
            effect: *effect,
        },
        ContractType::Record(fs) => {
            ContractType::Record(fs.iter().map(|(n, t)| (n.clone(), substitute_bound(t, subst))).collect())
        }
        ContractType::Variant(fs) => {
            ContractType::Variant(fs.iter().map(|(n, t)| (n.clone(), substitute_bound(t, subst))).collect())
        }
        ContractType::Opaque(id) => ContractType::Opaque(id.clone()),
        ContractType::Mu { def, args } => {
            ContractType::Mu { def: def.clone(), args: args.iter().map(|a| substitute_bound(a, subst)).collect() }
        }
    }
}

/// Interns shared recursive definitions while contracts are extracted in one checking session. Definitions
/// are keyed by their type declaration and the resolved effects of their function slots. Repeated references
/// share one [`ContractMu`] instead of copying its body.
pub(crate) struct MuConverter {
    definitions: HashMap<(usize, Vec<Effect>), Arc<ContractMu>>,
}

impl MuConverter {
    pub(crate) fn new() -> MuConverter {
        MuConverter { definitions: HashMap::new() }
    }

    fn definition(&mut self, def: &Rc<MuDef>, effects: &[Effect]) -> Arc<ContractMu> {
        let key = (Rc::as_ptr(def) as usize, effects.to_vec());
        if let Some(definition) = self.definitions.get(&key) {
            return definition.clone();
        }
        let mut cursor = 0;
        let body = self.term_from_desc(&def.body, effects, &mut cursor);
        debug_assert_eq!(cursor, effects.len(), "recursive contract effects are consumed in traversal order");
        let definition = Arc::new(ContractMu {
            name: def.name.to_string(),
            params: def.params.iter().map(|p| p.to_string()).collect(),
            body,
        });
        self.definitions.insert(key, definition.clone());
        definition
    }

    fn term_from_desc(&mut self, d: &TypeDesc, effects: &[Effect], cursor: &mut usize) -> ContractType {
        match d {
            TypeDesc::Unit => ContractType::Unit,
            TypeDesc::Bool => ContractType::Bool,
            TypeDesc::Int => ContractType::Int,
            TypeDesc::Float => ContractType::Float,
            TypeDesc::String => ContractType::String,
            TypeDesc::Type => ContractType::Type,
            TypeDesc::Data => ContractType::Data,
            TypeDesc::List(e) => ContractType::List(Box::new(self.term_from_desc(e, effects, cursor))),
            TypeDesc::Func(ps, r) => {
                let effect = *effects.get(*cursor).unwrap_or(&Effect::default());
                *cursor += 1;
                ContractType::Fn {
                    params: ps.iter().map(|p| self.term_from_desc(p, effects, cursor)).collect(),
                    ret: Box::new(self.term_from_desc(r, effects, cursor)),
                    effect,
                }
            }
            TypeDesc::Record(fs) => {
                ContractType::Record(fs.iter().map(|(n, t)| (n.to_string(), self.term_from_desc(t, effects, cursor))).collect())
            }
            TypeDesc::Variant(fs) => {
                ContractType::Variant(fs.iter().map(|(n, t)| (n.to_string(), self.term_from_desc(t, effects, cursor))).collect())
            }
            TypeDesc::Opaque(id) => ContractType::Opaque(id.to_string()),
            TypeDesc::Mu(def, args) => {
                let start = *cursor;
                let end = (start + def.effs).min(effects.len());
                *cursor = end;
                let inner_effects = effects.get(start..end).unwrap_or(&[]);
                let inner = self.definition(def, inner_effects);
                ContractType::Mu {
                    def: inner,
                    args: args.iter().map(|a| self.term_from_desc(a, effects, cursor)).collect(),
                }
            }
            TypeDesc::Bound(i) => ContractType::Bound(*i as usize),
            TypeDesc::Param(..) => ContractType::Data,
        }
    }
}

struct Builder<'a> {
    tcx: &'a TypeCtx,
    sources: &'a SourceMap,
    mu: &'a mut MuConverter,
    ids: Vec<u32>,
    index: HashMap<u32, usize>,
    visited: HashSet<u32>,
}

impl Builder<'_> {
    fn collect(&mut self, ty: &Ty) {
        match self.tcx.resolve(ty) {
            Ty::Var(v) => {
                if !self.visited.insert(v) {
                    return;
                }
                self.index.insert(v, self.ids.len());
                self.ids.push(v);
                let cons = self.tcx.var_cons(v).clone();
                self.collect_cons(&cons);
            }
            Ty::Prim(_) | Ty::Opaque(_) => {}
            Ty::List(e) => self.collect(&e),
            Ty::Fn(f) => {
                for p in &f.params {
                    self.collect(p);
                }
                self.collect(&f.ret);
            }
            Ty::Record(fs) | Ty::Variant(fs) => {
                for (_, t) in &fs {
                    self.collect(t);
                }
            }
            Ty::Mu(_, args, _) => {
                for a in &args {
                    self.collect(a);
                }
            }
        }
    }

    fn collect_cons(&mut self, cons: &Cons) {
        for (_, t) in &cons.fields {
            self.collect(t);
        }
        for (_, t) in &cons.alts {
            self.collect(t);
        }
        for c in cons.cases.iter().chain(&cons.handles) {
            self.collect(&c.other);
            self.collect(&c.ret);
        }
    }

    fn build(&mut self, ty: &Ty) -> ContractType {
        match self.tcx.resolve(ty) {
            Ty::Var(v) => ContractType::Var(self.index[&v]),
            Ty::Prim(p) => match p {
                Prim::Unit => ContractType::Unit,
                Prim::Bool => ContractType::Bool,
                Prim::Int => ContractType::Int,
                Prim::Float => ContractType::Float,
                Prim::String => ContractType::String,
                Prim::Type => ContractType::Type,
                Prim::Data => ContractType::Data,
            },
            Ty::List(e) => ContractType::List(Box::new(self.build(&e))),
            Ty::Fn(f) => ContractType::Fn {
                params: f.params.iter().map(|p| self.build(p)).collect(),
                ret: Box::new(self.build(&f.ret)),
                effect: Effect::from_atoms(self.tcx.eff_atoms(f.eff)),
            },
            Ty::Record(fs) => ContractType::Record(fs.iter().map(|(n, t)| (n.to_string(), self.build(t))).collect()),
            Ty::Variant(fs) => ContractType::Variant(fs.iter().map(|(n, t)| (n.to_string(), self.build(t))).collect()),
            Ty::Opaque(id) => ContractType::Opaque(id.to_string()),
            Ty::Mu(def, args, effects) => {
                let effects: Vec<Effect> = effects.iter().map(|e| Effect::from_atoms(self.tcx.eff_atoms(*e))).collect();
                let def = self.mu.definition(&def, &effects);
                ContractType::Mu { def, args: args.iter().map(|a| self.build(a)).collect() }
            }
        }
    }

    fn build_cons(&mut self, id: u32, cons: &Cons) -> Constraints {
        let mut fields: Vec<(String, ContractType)> = cons.fields.iter().map(|(n, t)| (n.to_string(), self.build(t))).collect();
        fields.sort_by(|a, b| a.0.cmp(&b.0));
        let mut field_origins = BTreeMap::new();
        for (label, _) in &fields {
            if let Some(span) = self.tcx.field_origin(id, label) {
                field_origins.insert(label.clone(), self.sources.location(span));
            }
        }
        let mut alts: Vec<(String, ContractType)> = cons.alts.iter().map(|(n, t)| (n.to_string(), self.build(t))).collect();
        alts.sort_by(|a, b| a.0.cmp(&b.0));
        let cases = cons.cases.iter().map(|c| self.build_case(c)).collect();
        let handles = cons.handles.iter().map(|c| self.build_case(c)).collect();
        Constraints { num: cons.num, eq: cons.eq, ord: cons.ord, scalar: cons.scalar, fields, alts, cases, handles, field_origins }
    }

    fn build_case(&mut self, c: &Case) -> CaseConstraint {
        CaseConstraint {
            other: self.build(&c.other),
            result: self.build(&c.ret),
            effect: Effect::from_atoms(self.tcx.eff_atoms(c.eff)),
            partial: c.partial,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn handler_record(open: bool) -> TypeScheme {
        let handler = ContractType::Fn {
            params: vec![ContractType::Int],
            ret: Box::new(ContractType::String),
            effect: Effect::default(),
        };
        let handler_record = if open {
            ContractType::Var(0)
        } else {
            ContractType::Record(vec![("a".into(), handler.clone())])
        };
        let vars = vec![
            ContractVar {
                kind: ContractVarKind::Forall,
                constraints: Constraints { fields: vec![("a".into(), handler)], ..Constraints::default() },
            },
            ContractVar {
                kind: ContractVarKind::Forall,
                constraints: Constraints {
                    cases: vec![CaseConstraint {
                        other: handler_record,
                        result: ContractType::String,
                        effect: Effect::default(),
                        partial: false,
                    }],
                    ..Constraints::default()
                },
            },
        ];
        TypeScheme { vars, ty: ContractType::Var(1) }
    }

    #[test]
    fn open_handler_records_do_not_close_variant_alternatives() {
        let scheme = handler_record(true);
        scheme.validate_value(&Value::variant("b", Value::Unit)).unwrap();
        scheme.validate_value(&Value::variant("a", Value::Int(1))).unwrap();
    }

    #[test]
    fn closed_handler_records_close_variant_alternatives() {
        let scheme = handler_record(false);
        let error = scheme.validate_value(&Value::variant("b", Value::Unit)).unwrap_err();
        assert!(error.message.unwrap().contains("no alternative"));
        scheme.validate_value(&Value::variant("a", Value::Int(1))).unwrap();
    }
}
