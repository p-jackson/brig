/// A text that is none of the words a fixed list has.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("not a word this version of brig knows")]
pub struct NotAWord;

macro_rules! words {
    ($name:ident { $($variant:ident = $word:literal),+ $(,)? }) => {
        $crate::words::words!(host $name { $($variant = $word),+ });

        impl From<$name> for brig_proto::worker::$name {
            fn from(value: $name) -> Self {
                match value {
                    $($name::$variant => Self::$variant),+
                }
            }
        }

        impl $name {
            #[must_use]
            pub const fn from_worker(sent: brig_proto::worker::$name) -> Option<Self> {
                match sent {
                    brig_proto::worker::$name::Unspecified => None,
                    $(brig_proto::worker::$name::$variant => Some(Self::$variant)),+
                }
            }
        }
    };
    (host $name:ident { $($variant:ident = $word:literal),+ $(,)? }) => {
        $crate::words::words!(only $name { $($variant = $word),+ });

        impl $name {
            #[must_use]
            pub const fn from_wire(sent: brig_proto::host::$name) -> Option<Self> {
                match sent {
                    brig_proto::host::$name::Unspecified => None,
                    $(brig_proto::host::$name::$variant => Some(Self::$variant)),+
                }
            }
        }

        impl From<$name> for brig_proto::host::$name {
            fn from(value: $name) -> Self {
                match value {
                    $($name::$variant => Self::$variant),+
                }
            }
        }
    };
    (only $name:ident { $($variant:ident = $word:literal),+ $(,)? }) => {
        impl $name {
            pub const WORDS: &'static [&'static str] = &[$($word),+];

            #[must_use]
            pub const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $word),+
                }
            }
        }

        impl std::str::FromStr for $name {
            type Err = $crate::NotAWord;

            fn from_str(text: &str) -> Result<Self, $crate::NotAWord> {
                match text {
                    $($word => Ok(Self::$variant),)+
                    _ => Err($crate::NotAWord),
                }
            }
        }
    };
}

pub(crate) use words;
