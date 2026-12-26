//! Native registry (interface metadata plus optional in-process implementations) and explicit host context.

use crate::syntax::Availability;
use crate::types::TypeDesc;
use crate::value::{OpaqueValue, Value};
use std::any::Any;
use std::cell::Cell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

/// The stage an execution context runs in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// Explicit compile-time preparation (`[% ...]` including `{!assert ...}`, static Type computation).
    Static,
    /// Runtime evaluation with host context.
    Runtime,
}

/// Call-specific context passed to a native callback. There are no ambient globals: inputs and capabilities
/// are explicit.
pub struct NativeCtx<'a> {
    pub stage: Stage,
    pub api_id: &'a str,
    pub inputs: &'a HashMap<String, Value>,
    pub capabilities: &'a HashSet<String>,
}

impl<'a> NativeCtx<'a> {
    pub fn input(&self, key: &str) -> Result<Value, String> {
        self.inputs.get(key).cloned().ok_or_else(|| format!("host input {:?} is not provided", key))
    }
}

pub type NativeCallback = Rc<dyn Fn(&mut NativeCtx, &[Value]) -> Result<Value, String>>;

#[derive(Clone)]
pub struct NativeEntry {
    pub api_id: String,
    pub version: String,
    /// `params` and `ret` form a monomorphic contract. A polymorphic native declared in Lamlet must be
    /// registered as an implementation only (see [`NativeImplementation`]); a full entry is incompatible
    /// with a polymorphic declaration.
    pub params: Vec<TypeDesc>,
    pub ret: TypeDesc,
    pub availability: Availability,
    /// Capability names the caller's context must grant.
    pub capabilities: Vec<String>,
    /// `None` in an interface-only registry.
    pub callback: Option<NativeCallback>,
    /// Documentation written above the generated `[Native ...]` declaration (`NativeRegistry::declarations`).
    /// It does not affect checking, linking, or the fingerprint.
    pub doc: Option<String>,
}

/// A native implementation supplied without contract metadata. The Lamlet `[Native ...]` declaration is then
/// the contract; the backend only says how the API id is implemented and identifies that implementation.
/// This is also how a polymorphic native declared in Lamlet is implemented.
#[derive(Clone)]
pub struct NativeImplementation {
    pub api_id: String,
    pub version: String,
    pub capabilities: Vec<String>,
    pub callback: NativeCallback,
}

/// The implementation an engine would call for an API id.
pub(crate) enum NativeImplRef<'a> {
    Entry(&'a NativeEntry),
    Registered(&'a NativeImplementation),
}

impl NativeImplRef<'_> {
    pub(crate) fn callback(&self) -> &NativeCallback {
        match self {
            NativeImplRef::Entry(e) => e.callback.as_ref().expect("an entry implementation has a callback"),
            NativeImplRef::Registered(i) => &i.callback,
        }
    }

    pub(crate) fn capabilities(&self) -> &[String] {
        match self {
            NativeImplRef::Entry(e) => &e.capabilities,
            NativeImplRef::Registered(i) => &i.capabilities,
        }
    }

    pub(crate) fn version(&self) -> &str {
        match self {
            NativeImplRef::Entry(e) => &e.version,
            NativeImplRef::Registered(i) => &i.version,
        }
    }
}

#[derive(Clone)]
pub struct NativeTypeEntry {
    pub type_id: String,
    pub version: String,
}

/// Authoritative native metadata and (optionally) implementations.
#[derive(Clone, Default)]
pub struct NativeRegistry {
    pub entries: HashMap<String, NativeEntry>,
    /// Implementations supplied without contract metadata; the declaration in a document supplies the contract.
    pub implementations: HashMap<String, NativeImplementation>,
    pub types: HashMap<String, NativeTypeEntry>,
}

/// API ID of the standard clock read by `std.time`.
pub const STD_TIME_API: &str = "std.time/now";
/// Host input key holding the Unix timestamp snapshot (Int seconds) for one evaluation or batch.
pub const TIME_INPUT: &str = "std.time";

impl NativeRegistry {
    /// A registry containing the standard natives that `std` declares (currently `std.time/now`).
    pub fn new() -> NativeRegistry {
        let mut r = NativeRegistry::empty();
        r.register_fn(STD_TIME_API, vec![], TypeDesc::Int, Availability::Runtime, |ctx, _| match ctx.input(TIME_INPUT)? {
            Value::Int(t) => Ok(Value::Int(t)),
            other => Err(format!("host input {:?} must be an Int Unix timestamp, found {}", TIME_INPUT, other.type_name())),
        })
        .expect("standard natives");
        r
    }

    /// A registry with no entries at all (programs importing `std` will not link against it).
    pub fn empty() -> NativeRegistry {
        NativeRegistry::default()
    }

    /// Replace (or add) an entry, for hosts that provide their own implementation of a standard API.
    pub fn replace(&mut self, entry: NativeEntry) -> Result<(), String> {
        for t in entry.params.iter().chain(std::iter::once(&entry.ret)) {
            self.check_marshalable(t)?;
        }
        if entry.callback.is_some() {
            self.implementations.remove(&entry.api_id);
        }
        self.entries.insert(entry.api_id.clone(), entry);
        Ok(())
    }

    pub fn register_type(&mut self, type_id: &str, version: &str) -> Result<(), String> {
        if self.types.contains_key(type_id) {
            return Err(format!("native type {:?} is already registered", type_id));
        }
        self.types.insert(type_id.into(), NativeTypeEntry { type_id: type_id.into(), version: version.into() });
        Ok(())
    }

    pub fn register(&mut self, entry: NativeEntry) -> Result<(), String> {
        if self.entries.contains_key(&entry.api_id) {
            return Err(format!("native API {:?} is already registered", entry.api_id));
        }
        if entry.callback.is_some() && self.implementations.contains_key(&entry.api_id) {
            return Err(format!("native API {:?} already has an implementation", entry.api_id));
        }
        for t in entry.params.iter().chain(std::iter::once(&entry.ret)) {
            self.check_marshalable(t)?;
        }
        self.entries.insert(entry.api_id.clone(), entry);
        Ok(())
    }

    /// Convenience registration of an in-process Rust callback.
    pub fn register_fn(
        &mut self,
        api_id: &str,
        params: Vec<TypeDesc>,
        ret: TypeDesc,
        availability: Availability,
        f: impl Fn(&mut NativeCtx, &[Value]) -> Result<Value, String> + 'static,
    ) -> Result<(), String> {
        self.register(NativeEntry {
            api_id: api_id.into(),
            version: "1".into(),
            params,
            ret,
            availability,
            capabilities: vec![],
            callback: Some(Rc::new(f)),
            doc: None,
        })
    }

    /// Register an implementation for a native whose contract comes from a `[Native ...]` declaration.
    pub fn register_implementation(&mut self, implementation: NativeImplementation) -> Result<(), String> {
        if self.implementations.contains_key(&implementation.api_id)
            || self.entries.get(&implementation.api_id).is_some_and(|e| e.callback.is_some())
        {
            return Err(format!("native API {:?} already has an implementation", implementation.api_id));
        }
        self.implementations.insert(implementation.api_id.clone(), implementation);
        Ok(())
    }

    /// Install an implementation, replacing an existing one. If contract metadata for the id is registered, the
    /// implementation adopts that contract; otherwise the declaration in Lamlet source is the contract.
    pub fn set_implementation(&mut self, implementation: NativeImplementation) -> Result<(), String> {
        if let Some(entry) = self.entries.get_mut(&implementation.api_id) {
            entry.callback = Some(implementation.callback);
            entry.version = implementation.version;
            entry.capabilities = implementation.capabilities;
            self.implementations.remove(&implementation.api_id);
            return Ok(());
        }
        self.implementations.insert(implementation.api_id.clone(), implementation);
        Ok(())
    }

    /// Register a callback for an API id declared in Lamlet source.
    /// This is the path for a polymorphic native: the declaration in Lamlet supplies the scheme.
    pub fn implement(
        &mut self,
        api_id: &str,
        version: &str,
        capabilities: Vec<String>,
        callback: impl Fn(&mut NativeCtx, &[Value]) -> Result<Value, String> + 'static,
    ) -> Result<(), String> {
        self.register_implementation(NativeImplementation { api_id: api_id.into(), version: version.into(), capabilities, callback: Rc::new(callback) })
    }

    /// The implementation this registry would call, or `None` when the API id only has contract metadata.
    pub(crate) fn implementation(&self, api_id: &str) -> Option<NativeImplRef<'_>> {
        match self.entries.get(api_id) {
            Some(entry) if entry.callback.is_some() => Some(NativeImplRef::Entry(entry)),
            _ => self.implementations.get(api_id).map(NativeImplRef::Registered),
        }
    }

    /// Whether an implementation is available to call for the API id.
    pub fn has_implementation(&self, api_id: &str) -> bool {
        self.implementation(api_id).is_some()
    }

    /// Metadata without implementations, for interface-only checking.
    pub fn interface_only(&self) -> NativeRegistry {
        let mut r = self.clone();
        for e in r.entries.values_mut() {
            e.callback = None;
        }
        r.implementations.clear();
        r
    }

    fn check_marshalable(&self, t: &TypeDesc) -> Result<(), String> {
        for id in native_signature_types(t)? {
            if !self.types.contains_key(&*id) {
                return Err(format!("native type {:?} is used in a signature but not registered", id));
            }
        }
        Ok(())
    }

    /// Stable fingerprint of the registry metadata (for cache identity).
    pub fn fingerprint(&self) -> u64 {
        let mut ids: Vec<String> = self
            .entries
            .values()
            .map(|e| {
                format!(
                    "{}@{}:{:?}->{}:{}:{:?}",
                    e.api_id,
                    e.version,
                    e.params.iter().map(|p| p.to_string()).collect::<Vec<_>>(),
                    e.ret,
                    e.availability.as_str(),
                    e.capabilities
                )
            })
            .collect();
        ids.extend(self.implementations.values().map(|i| format!("impl {}@{}:{:?}", i.api_id, i.version, i.capabilities)));
        ids.extend(self.types.values().map(|t| format!("type {}@{}", t.type_id, t.version)));
        ids.sort();
        crate::fnv1a(ids.join("\n").as_bytes())
    }
}

/// The opaque type ids in a native signature, rejecting shapes native calls cannot marshal.
pub(crate) fn native_signature_types(t: &TypeDesc) -> Result<Vec<Rc<str>>, String> {
    let mut ids = Vec::new();
    collect_native_signature_types(t, &mut ids, false)?;
    Ok(ids)
}

/// The same check for one part of a polymorphic native signature, where `Param` placeholders are the declared
/// type variables.
pub(crate) fn native_scheme_signature_types(t: &TypeDesc) -> Result<Vec<Rc<str>>, String> {
    let mut ids = Vec::new();
    collect_native_signature_types(t, &mut ids, true)?;
    Ok(ids)
}

fn collect_native_signature_types(t: &TypeDesc, ids: &mut Vec<Rc<str>>, allow_params: bool) -> Result<(), String> {
    match t {
        TypeDesc::Func(..) => Err("function-typed native arguments/results (callbacks) are not supported in v1".into()),
        TypeDesc::Mu(..) | TypeDesc::Bound(_) => {
            Err("recursive types in native arguments/results are not supported in v1".into())
        }
        TypeDesc::Param(..) if !allow_params => Err("type placeholders in native arguments/results are not allowed".into()),
        TypeDesc::Param(..) => Ok(()),
        TypeDesc::Opaque(id) => {
            ids.push(id.clone());
            Ok(())
        }
        TypeDesc::List(t) => collect_native_signature_types(t, ids, allow_params),
        TypeDesc::Record(fs) | TypeDesc::Variant(fs) => {
            for (_, t) in fs {
                collect_native_signature_types(t, ids, allow_params)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// Create an opaque native value of a registered type.
pub fn opaque(type_id: &str, data: impl Any, release: Option<crate::value::Release>) -> Value {
    Value::Opaque(Rc::new(OpaqueValue { type_id: Rc::from(type_id), data: Box::new(data), release }))
}

/// Explicit host inputs and granted capabilities for one call or batch.
#[derive(Clone, Default)]
pub struct HostContext {
    pub inputs: HashMap<String, Value>,
    pub capabilities: HashSet<String>,
}

impl HostContext {
    pub fn with_input(mut self, key: &str, v: Value) -> HostContext {
        self.inputs.insert(key.into(), v);
        self
    }
    /// Supply the Unix timestamp snapshot returned by `std.time` for this evaluation.
    pub fn with_time(self, unix_seconds: i64) -> HostContext {
        self.with_input(TIME_INPUT, Value::Int(unix_seconds))
    }

    /// Supply the current system time as the snapshot (the host's explicit choice to read its clock once).
    pub fn with_current_time(self) -> HostContext {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        self.with_time(now)
    }

    pub fn grant(mut self, cap: &str) -> HostContext {
        self.capabilities.insert(cap.into());
        self
    }
}

/// Explicit inputs for static preparation (`[% ...]`). They are plain data, immutable for one check, and part of
/// the checked document's fingerprint.
#[derive(Clone)]
pub struct CompileInputs {
    inputs: BTreeMap<String, (Value, u64)>,
    fingerprint: Cell<Option<u64>>,
}

impl Default for CompileInputs {
    fn default() -> CompileInputs {
        CompileInputs { inputs: BTreeMap::new(), fingerprint: Cell::new(None) }
    }
}

impl CompileInputs {
    pub fn new() -> CompileInputs {
        CompileInputs::default()
    }

    /// Build a preparation input set in one step. Each value is validated and canonicalized once, and the
    /// completed set is fingerprinted once.
    pub fn from_inputs<I>(inputs: I) -> Result<CompileInputs, String>
    where
        I: IntoIterator<Item = (String, Value)>,
    {
        let mut result = CompileInputs::default();
        for (key, value) in inputs {
            let input = canonical_input(&key, value)?;
            result.inputs.insert(key, input);
        }
        let fingerprint = result.compute_fingerprint();
        result.fingerprint.set(Some(fingerprint));
        Ok(result)
    }

    /// Set a preparation input. Functions, native values, and opaque host values are rejected.
    pub fn set_input(&mut self, key: &str, value: Value) -> Result<(), String> {
        self.inputs.insert(key.into(), canonical_input(key, value)?);
        self.fingerprint.set(None);
        Ok(())
    }

    /// Builder form of [`CompileInputs::set_input`].
    pub fn with_input(mut self, key: &str, value: Value) -> Result<CompileInputs, String> {
        self.set_input(key, value)?;
        Ok(self)
    }

    /// Remove a preparation input.
    pub fn remove_input(&mut self, key: &str) -> Result<(), String> {
        self.inputs.remove(key);
        self.fingerprint.set(None);
        Ok(())
    }

    pub fn input(&self, key: &str) -> Option<&Value> {
        self.inputs.get(key).map(|(value, _)| value)
    }

    /// A stable fingerprint of the whole input set.
    pub fn fingerprint(&self) -> u64 {
        if let Some(fingerprint) = self.fingerprint.get() {
            return fingerprint;
        }
        let fingerprint = self.compute_fingerprint();
        self.fingerprint.set(Some(fingerprint));
        fingerprint
    }

    pub(crate) fn context(&self) -> HostContext {
        HostContext {
            inputs: self.inputs.iter().map(|(key, (value, _))| (key.clone(), value.clone())).collect(),
            capabilities: HashSet::new(),
        }
    }

    fn compute_fingerprint(&self) -> u64 {
        let mut hash = InputHash::new();
        hash.len(self.inputs.len() as u64);
        for (key, (_, value_hash)) in &self.inputs {
            hash.len(key.len() as u64);
            hash.bytes(key.as_bytes());
            hash.bytes(&value_hash.to_le_bytes());
        }
        hash.finish()
    }
}

fn canonical_input(key: &str, value: Value) -> Result<(Value, u64), String> {
    let data = crate::embed::Data::from_value(&value)
        .map_err(|message| format!("compile-time input {:?} must be plain data: {}", key, message))?;
    let value = data
        .to_value()
        .map_err(|message| format!("compile-time input {:?} must be plain data: {}", key, message))?;
    let hash = hash_compile_input(&value)
        .map_err(|message| format!("compile-time input {:?} must be plain data: {}", key, message))?;
    Ok((value, hash))
}

struct InputHash(u64);

impl InputHash {
    fn new() -> InputHash {
        InputHash(0xcbf29ce484222325)
    }

    fn bytes(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 ^= *byte as u64;
            self.0 = self.0.wrapping_mul(0x100000001b3);
        }
    }

    fn tag(&mut self, tag: u8) {
        self.bytes(&[tag]);
    }

    fn len(&mut self, len: u64) {
        self.bytes(&len.to_le_bytes());
    }

    fn string(&mut self, text: &str) {
        self.len(text.len() as u64);
        self.bytes(text.as_bytes());
    }

    fn finish(&self) -> u64 {
        self.0
    }
}

fn hash_compile_input(value: &Value) -> Result<u64, String> {
    let mut hash = InputHash::new();
    encode_compile_value(value, &mut hash)?;
    Ok(hash.finish())
}

fn encode_compile_value(value: &Value, hash: &mut InputHash) -> Result<(), String> {
    match value {
        Value::Unit => hash.tag(0),
        Value::Bool(boolean) => {
            hash.tag(1);
            hash.bytes(&[*boolean as u8]);
        }
        Value::Int(number) => {
            hash.tag(2);
            hash.bytes(&number.to_le_bytes());
        }
        Value::Float(number) => {
            hash.tag(3);
            hash.bytes(&(if *number == 0.0 { 0.0 } else { *number }).to_bits().to_le_bytes());
        }
        Value::Str(text) => {
            hash.tag(4);
            hash.string(text);
        }
        Value::List(list) => {
            hash.tag(5);
            let items = list.to_vec();
            hash.len(items.len() as u64);
            for item in &items {
                encode_compile_value(item, hash)?;
            }
        }
        Value::Record(fields) => {
            hash.tag(6);
            hash.len(fields.len() as u64);
            for (label, field) in fields.iter() {
                hash.string(label);
                encode_compile_value(field, hash)?;
            }
        }
        Value::Variant(variant) => {
            hash.tag(7);
            hash.string(&variant.0);
            encode_compile_value(&variant.1, hash)?;
        }
        Value::Type(ty) => {
            hash.tag(8);
            encode_compile_type(ty, hash);
        }
        other => return Err(format!("{} values cannot be hashed", other.type_name())),
    }
    Ok(())
}

fn encode_compile_type(ty: &TypeDesc, hash: &mut InputHash) {
    match ty {
        TypeDesc::Unit => hash.tag(0),
        TypeDesc::Bool => hash.tag(1),
        TypeDesc::Int => hash.tag(2),
        TypeDesc::Float => hash.tag(3),
        TypeDesc::String => hash.tag(4),
        TypeDesc::Type => hash.tag(5),
        TypeDesc::Data => hash.tag(6),
        TypeDesc::List(element) => {
            hash.tag(7);
            encode_compile_type(element, hash);
        }
        TypeDesc::Func(params, result) => {
            hash.tag(8);
            hash.len(params.len() as u64);
            for param in params {
                encode_compile_type(param, hash);
            }
            encode_compile_type(result, hash);
        }
        TypeDesc::Record(fields) => {
            hash.tag(9);
            hash.len(fields.len() as u64);
            for (label, field) in fields {
                hash.string(label);
                encode_compile_type(field, hash);
            }
        }
        TypeDesc::Variant(alternatives) => {
            hash.tag(10);
            hash.len(alternatives.len() as u64);
            for (label, alternative) in alternatives {
                hash.string(label);
                encode_compile_type(alternative, hash);
            }
        }
        TypeDesc::Opaque(id) => {
            hash.tag(11);
            hash.string(id);
        }
        TypeDesc::Mu(definition, args) => {
            hash.tag(12);
            hash.string(&definition.name);
            hash.len(definition.params.len() as u64);
            for param in &definition.params {
                hash.string(param);
            }
            encode_compile_type(&definition.body, hash);
            hash.len(args.len() as u64);
            for arg in args {
                encode_compile_type(arg, hash);
            }
        }
        TypeDesc::Bound(index) => {
            hash.tag(13);
            hash.bytes(&index.to_le_bytes());
        }
        TypeDesc::Param(id, name) => {
            hash.tag(14);
            hash.bytes(&id.to_le_bytes());
            hash.string(name);
        }
    }
}

/// Whether a value holds no function or native value anywhere (what a `Data` value may be).
fn is_plain_data(v: &Value) -> bool {
    let mut work = vec![v.clone()];
    while let Some(x) = work.pop() {
        match &x {
            Value::List(l) => work.extend(l.iter()),
            Value::Record(fs) => work.extend(fs.iter().map(|f| f.1.clone())),
            Value::Variant(p) => work.push(p.1.clone()),
            Value::Float(f) if !f.is_finite() => return false,
            x if !x.is_data() => return false,
            _ => {}
        }
    }
    true
}

/// Check that a value conforms to a descriptor (used to validate native arguments and results).
pub fn conforms(v: &Value, t: &TypeDesc) -> bool {
    match (t, v) {
        (TypeDesc::Unit, Value::Unit) => true,
        (TypeDesc::Bool, Value::Bool(_)) => true,
        (TypeDesc::Int, Value::Int(_)) => true,
        (TypeDesc::Float, Value::Float(f)) => f.is_finite() && !(*f == 0.0 && f.is_sign_negative()),
        (TypeDesc::String, Value::Str(_)) => true,
        (TypeDesc::Type, Value::Type(_)) => true,
        (TypeDesc::Data, x) => is_plain_data(x),
        (TypeDesc::List(e), Value::List(l)) => l.iter().all(|x| conforms(&x, e)),
        (TypeDesc::Record(fs), Value::Record(r)) => {
            fs.len() == r.len() && fs.iter().zip(r.iter()).all(|((n, t), (m, x))| n == m && conforms(x, t))
        }
        (TypeDesc::Variant(alts), Value::Variant(x)) => alts.iter().any(|(n, t)| *n == x.0 && conforms(&x.1, t)),
        (TypeDesc::Opaque(id), Value::Opaque(o)) => *id == o.type_id,
        (TypeDesc::Mu(def, args), x) => conforms(x, &def.unfold(args)),
        _ => false,
    }
}
