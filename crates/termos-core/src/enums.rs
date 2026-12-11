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
