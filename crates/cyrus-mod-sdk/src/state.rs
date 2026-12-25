//! Values a mod keeps between frames. wasvy starts a fresh instance of the mod for every system
//! call, so statics and `thread_local!`s are gone by the next frame; the host's memory keeps
//! lists of numbers instead, and `Persist` turns a mod's own type into one.

/// A type the host can keep for the session as a list of numbers.
pub trait Persist: Sized {
    fn pack(&self) -> Vec<f32>;
    /// The value back from what `pack` made; `None` for a list that does not fit (stale or
    /// corrupted), which counts as nothing kept.
    fn unpack(values: &[f32]) -> Option<Self>;
}

impl Persist for f32 {
    fn pack(&self) -> Vec<f32> {
        vec![*self]
    }

    fn unpack(values: &[f32]) -> Option<Self> {
        match values {
            &[value] => Some(value),
            _ => None,
        }
    }
}

impl<const N: usize> Persist for [f32; N] {
    fn pack(&self) -> Vec<f32> {
        self.to_vec()
    }

    fn unpack(values: &[f32]) -> Option<Self> {
        values.try_into().ok()
    }
}

impl<const N: usize> Persist for [u64; N] {
    fn pack(&self) -> Vec<f32> {
        self.iter()
            .flat_map(|value| (0..4).map(move |i| ((value >> (i * 16)) & 65535) as f32))
            .collect()
    }
    fn unpack(values: &[f32]) -> Option<Self> {
        (values.len() == N * 4
            && values
                .iter()
                .all(|v| v.is_finite() && (0.0..=65535.0).contains(v) && v.fract() == 0.0))
        .then(|| {
            std::array::from_fn(|index| {
                values[index * 4..index * 4 + 4]
                    .iter()
                    .enumerate()
                    .fold(0, |value, (i, n)| value | ((*n as u64) << (i * 16)))
            })
        })
    }
}

/// Lifetime of a typed state key. World state also follows the loaded mod incarnation.
#[derive(Clone, Copy, Debug)]
pub enum StateScope {
    Session,
    World,
    Instance,
}
impl StateScope {
    pub(crate) const fn code(self) -> u32 {
        match self {
            Self::Session => 0,
            Self::World => 1,
            Self::Instance => 2,
        }
    }
}
/// A schema version and lifetime travel with every read and write of this key.
pub struct StateKey<T> {
    pub(crate) name: &'static str,
    pub(crate) version: u32,
    pub(crate) scope: StateScope,
    value: std::marker::PhantomData<fn() -> T>,
}
impl<T> Copy for StateKey<T> {}
impl<T> Clone for StateKey<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> StateKey<T> {
    pub const fn new(name: &'static str, version: u32, scope: StateScope) -> Self {
        Self {
            name,
            version,
            scope,
            value: std::marker::PhantomData,
        }
    }
    pub const fn world(name: &'static str, version: u32) -> Self {
        Self::new(name, version, StateScope::World)
    }
    pub const fn session(name: &'static str, version: u32) -> Self {
        Self::new(name, version, StateScope::Session)
    }
    pub const fn instance(name: &'static str, version: u32) -> Self {
        Self::new(name, version, StateScope::Instance)
    }
}
impl Persist for u64 {
    fn pack(&self) -> Vec<f32> {
        [*self].pack()
    }
    fn unpack(values: &[f32]) -> Option<Self> {
        <[u64; 1]>::unpack(values).map(|[value]| value)
    }
}
