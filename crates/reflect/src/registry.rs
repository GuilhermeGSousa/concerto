use std::{
    any::{Any, TypeId},
    collections::HashMap,
    sync::Arc,
};

use crate::Reflect;

/// Data about a type that is stored on its registration, keyed by its own type.
pub trait TypeData: Send + Sync + 'static {}

/// Builds `Self` for the concrete type `T`.
pub trait FromType<T> {
    /// Builds the data for `T`.
    fn from_type() -> Self;
}

/// Implemented by the derive; produces `T`'s registration with its declared type data.
pub trait GetTypeRegistration: Reflect {
    /// Returns `T`'s registration, holding the type data its derive declared.
    fn get_type_registration() -> TypeRegistration;

    /// Registers the types this one holds.
    fn register_dependencies(_registry: &mut TypeRegistry) {}
}

/// One registered type: its names and the type data it was declared to support.
pub struct TypeRegistration {
    type_id: TypeId,
    type_path: &'static str,
    short_name: &'static str,
    data: HashMap<TypeId, Box<dyn Any + Send + Sync>>,
}

impl TypeRegistration {
    /// A registration for `T` with no type data yet.
    pub fn of<T: Reflect>() -> Self {
        let type_path = std::any::type_name::<T>();
        Self {
            type_id: TypeId::of::<T>(),
            type_path,
            short_name: short_name(type_path),
            data: HashMap::new(),
        }
    }

    /// Returns the registered type's [`TypeId`].
    pub fn type_id(&self) -> TypeId {
        self.type_id
    }

    /// The canonical full path, e.g. `concerto_foundation::transform::Transform`.
    pub fn type_path(&self) -> &'static str {
        self.type_path
    }

    /// The final `::` segment, e.g. `Transform`.
    pub fn short_name(&self) -> &'static str {
        self.short_name
    }

    /// Returns the type data `D`, or `None` when the type was not registered with it.
    pub fn data<D: TypeData>(&self) -> Option<&D> {
        self.data
            .get(&TypeId::of::<D>())
            .and_then(|data| data.downcast_ref::<D>())
    }

    /// Stores `data`, replacing any earlier type data of the same type.
    pub fn insert<D: TypeData>(&mut self, data: D) {
        self.data.insert(TypeId::of::<D>(), Box::new(data));
    }
}

fn short_name(type_path: &'static str) -> &'static str {
    let without_generics = type_path.split('<').next().unwrap_or(type_path);
    let start = without_generics.rfind("::").map_or(0, |index| index + 2);
    &type_path[start..]
}

/// Every registered type, by `TypeId`, with what it was declared to support.
pub struct TypeRegistry {
    registrations: HashMap<TypeId, Arc<TypeRegistration>>,
    by_path: HashMap<&'static str, TypeId>,
    by_short_name: HashMap<&'static str, TypeId>,
}

impl Default for TypeRegistry {
    /// A registry holding the built-in leaves that have a JSON codec.
    fn default() -> Self {
        let mut registry = Self {
            registrations: HashMap::new(),
            by_path: HashMap::new(),
            by_short_name: HashMap::new(),
        };
        crate::leaves::register_json_leaves(&mut registry);
        registry
    }
}

impl TypeRegistry {
    /// Adds `T`, every type data its derive declared, and the types it holds; registering twice changes nothing.
    pub fn register<T: GetTypeRegistration>(&mut self) {
        if self.registrations.contains_key(&TypeId::of::<T>()) {
            return;
        }
        self.add(T::get_type_registration());
        T::register_dependencies(self);
    }

    /// Adds a registration built by hand; one for a type already registered is ignored.
    pub fn add(&mut self, registration: TypeRegistration) {
        let type_id = registration.type_id;
        if self.registrations.contains_key(&type_id) {
            return;
        }
        self.by_path.insert(registration.type_path, type_id);
        if registration.short_name != registration.type_path {
            if let Some(previous) = self.by_short_name.get(registration.short_name)
                && let Some(previous) = self.registrations.get(previous)
            {
                log::warn!(
                    "Two types share the short name '{}': {} and {}; the short name now resolves to {}. Use the full path to name the other.",
                    registration.short_name,
                    previous.type_path,
                    registration.type_path,
                    registration.type_path
                );
            }
            self.by_short_name.insert(registration.short_name, type_id);
        }
        self.registrations.insert(type_id, Arc::new(registration));
    }

    /// The registration of the type `id`; it stays valid after the registry changes or is dropped.
    pub fn get(&self, id: TypeId) -> Option<Arc<TypeRegistration>> {
        self.registrations.get(&id).cloned()
    }

    /// Looks a type up by full path, or by short name when no full path matches.
    pub fn get_by_name(&self, name: &str) -> Option<Arc<TypeRegistration>> {
        self.by_path
            .get(name)
            .or_else(|| self.by_short_name.get(name))
            .and_then(|id| self.registrations.get(id))
            .cloned()
    }

    /// The type data `D` of the type `id`, if it was declared.
    pub fn get_type_data<D: TypeData>(&self, id: TypeId) -> Option<&D> {
        self.registrations
            .get(&id)
            .and_then(|registration| registration.data())
    }

    /// Returns every registration, in no particular order.
    pub fn iter(&self) -> impl Iterator<Item = Arc<TypeRegistration>> + '_ {
        self.registrations.values().cloned()
    }
}

/// Builds a `Default` value of the type.
#[derive(Clone, Copy)]
pub struct ReflectDefault {
    default: fn() -> Box<dyn Reflect>,
}

impl ReflectDefault {
    /// Returns a new boxed `Default` value of the registered type.
    pub fn default(&self) -> Box<dyn Reflect> {
        (self.default)()
    }
}

impl TypeData for ReflectDefault {}

impl<T: Reflect + Default> FromType<T> for ReflectDefault {
    fn from_type() -> Self {
        Self {
            default: || Box::new(T::default()),
        }
    }
}

/// Marks a type as bookkeeping that code maintains and nobody authors.
///
/// Tools that list a value's parts for a person may leave it out.
///
/// # Examples
///
/// ```
/// use concerto_reflect::{GetTypeRegistration, Reflect, ReflectInternal, TypeRegistry};
///
/// #[derive(Reflect)]
/// #[reflect(Internal)]
/// struct Bookkeeping;
///
/// #[derive(Reflect)]
/// struct Authored;
///
/// let mut types = TypeRegistry::default();
/// types.register::<Bookkeeping>();
/// types.register::<Authored>();
/// let internal = |id| types.get_type_data::<ReflectInternal>(id).is_some();
/// assert!(internal(std::any::TypeId::of::<Bookkeeping>()));
/// assert!(!internal(std::any::TypeId::of::<Authored>()));
/// ```
#[derive(Clone, Copy)]
pub struct ReflectInternal;

impl TypeData for ReflectInternal {}

impl<T> FromType<T> for ReflectInternal {
    fn from_type() -> Self {
        Self
    }
}

/// An enum's variant names, in declaration order; the derive registers it for every non-opaque enum.
pub struct ReflectEnumInfo {
    /// The variant names, in declaration order.
    pub variants: &'static [&'static str],
}

impl TypeData for ReflectEnumInfo {}

/// Marks `Option<T>`, which also carries a [`ReflectEnumInfo`] of `None` and `Some`.
pub struct ReflectOption;

impl TypeData for ReflectOption {}

/// Marks a type whose values are a [`List`](crate::List).
pub struct ReflectList;

impl TypeData for ReflectList {}
