//! Helper for string-backed enums stored as TEXT (variant name).

/// Declares a fieldless enum stored as TEXT (the variant name), with `as_str`, `parse`,
/// `ALL` and serde using the variant names.
///
/// Docs can be attached to the enum and to each variant:
///
/// ```
/// idazmahai_core::str_enum! {
///     /// How a thing is shipped.
///     pub enum Shipping {
///         /// By road.
///         Truck,
///         /// By air.
///         Plane,
///     }
/// }
/// assert_eq!(Shipping::parse("Plane").unwrap().as_str(), "Plane");
/// ```
///
/// The variant names are the stored values: renaming a variant needs a migration that
/// rewrites the column (and its CHECK constraint, which lists the allowed names).
#[macro_export]
macro_rules! str_enum {
    ($(#[$m:meta])* $vis:vis enum $name:ident { $($(#[$vm:meta])* $v:ident),+ $(,)? }) => {
        $(#[$m])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
        $vis enum $name { $($(#[$vm])* $v),+ }
        impl $name {
            /// Every variant, in declaration order (for pickers and exhaustive tests).
            pub const ALL: &'static [$name] = &[$($name::$v),+];
            /// The stored/displayed name (the variant name).
            pub fn as_str(self) -> &'static str {
                match self { $($name::$v => stringify!($v)),+ }
            }
            /// Inverse of [`Self::as_str`]; unknown names are [`DomainError::Invalid`](crate::rules::DomainError::Invalid).
            pub fn parse(s: &str) -> $crate::rules::DomainResult<Self> {
                match s {
                    $(stringify!($v) => Ok($name::$v),)+
                    _ => Err($crate::rules::DomainError::invalid(stringify!($name), s.to_string())),
                }
            }
        }
    };
}

/// Implements [`crate::meta::Record`] for a struct with a `meta: Meta` field.
#[macro_export]
macro_rules! impl_record {
    ($t:ty, $name:literal) => {
        impl $crate::meta::Record for $t {
            const RECORD_TYPE: &'static str = $name;
            fn meta(&self) -> &$crate::meta::Meta {
                &self.meta
            }
            fn meta_mut(&mut self) -> &mut $crate::meta::Meta {
                &mut self.meta
            }
        }
    };
}

/// Generates `set_<field>(self, clock, value)` methods that go through `Self::edit`.
#[macro_export]
macro_rules! setters {
    ($($fn_name:ident => $field:ident : $ty:ty),* $(,)?) => {
        $(
            #[doc = concat!("Sets `", stringify!($field), "`. Goes through `Self::edit`: only on an Active record (**L3**), bumps `updated_at` (**L9**) and re-runs the record's checks.")]
            pub fn $fn_name(self, clock: &dyn $crate::time::Clock, value: $ty) -> $crate::rules::DomainResult<Self> {
                self.edit(clock, |v| {
                    v.$field = value;
                    Ok(())
                })
            }
        )*
    };
}
