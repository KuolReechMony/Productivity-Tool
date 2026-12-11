//! Helper for string-backed enums stored as TEXT (variant name).

/// Declares an enum with `as_str`, `parse`, `ALL` and serde (variant names).
#[macro_export]
macro_rules! str_enum {
    ($(#[$m:meta])* $vis:vis enum $name:ident { $($v:ident),+ $(,)? }) => {
        $(#[$m])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
        $vis enum $name { $($v),+ }
        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$v),+];
            pub fn as_str(self) -> &'static str {
                match self { $($name::$v => stringify!($v)),+ }
            }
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
            pub fn $fn_name(self, clock: &dyn $crate::time::Clock, value: $ty) -> $crate::rules::DomainResult<Self> {
                self.edit(clock, |v| {
                    v.$field = value;
                    Ok(())
                })
            }
        )*
    };
}
