use std::any::{Any, TypeId, type_name};
use std::fmt::Display;
use std::marker::PhantomData;
use std::str::FromStr;

type Value = Box<dyn Any>;
type Completer = Box<dyn Fn(&str) -> Vec<String>>;

pub trait Flags: Sized + 'static {
    fn slots() -> Vec<Slot>;

    fn from_slots(slots: Vec<Slot>) -> Option<Self>;
}

impl Flags for () {
    fn slots() -> Vec<Slot> {
        Vec::new()
    }

    fn from_slots(_: Vec<Slot>) -> Option<Self> {
        Some(())
    }
}

pub struct Slot {
    pub(crate) name: String,
    pub(crate) short: Option<char>,
    pub(crate) help: &'static str,
    pub(crate) kind: String,
    pub(crate) default: Option<String>,
    pub(crate) choices: &'static [&'static str],
    pub(crate) required: bool,
    pub(crate) switch: bool,
    pub(crate) complete: Option<Completer>,
    value: Option<Value>,
    parse: fn(&str) -> Result<Value, String>,
}

impl Slot {
    pub(crate) fn set(&mut self, text: &str) -> Result<(), String> {
        if !self.choices.is_empty() && !self.choices.contains(&text) {
            return Err(format!("must be one of {}", self.choices.join(", ")));
        }
        self.value = Some((self.parse)(text)?);
        Ok(())
    }

    pub(crate) fn missing(&self) -> bool {
        self.value.is_none()
    }

    pub(crate) fn dashed(&self) -> String {
        dashed(&self.name)
    }

    #[doc(hidden)]
    pub fn take<T: 'static>(self) -> Option<T> {
        self.value?.downcast().ok().map(|value| *value)
    }
}

pub(crate) fn dashed(name: &str) -> String {
    if name.chars().count() == 1 {
        format!("-{name}")
    } else {
        format!("--{name}")
    }
}

pub struct Flag<T> {
    slot: Slot,
    field: PhantomData<fn() -> T>,
}

impl<T> Flag<T> {
    fn of<V: 'static>(value: Option<Value>, parse: fn(&str) -> Result<Value, String>) -> Self {
        let full = type_name::<V>();
        let base = full.split('<').next().unwrap_or(full);
        Self {
            slot: Slot {
                name: String::new(),
                short: None,
                help: "",
                kind: base
                    .rsplit("::")
                    .next()
                    .unwrap_or(base)
                    .to_ascii_lowercase(),
                default: None,
                choices: &[],
                required: false,
                switch: TypeId::of::<V>() == TypeId::of::<bool>(),
                complete: None,
                value,
                parse,
            },
            field: PhantomData,
        }
    }

    pub fn short(mut self, letter: char) -> Self {
        self.slot.short = Some(letter);
        self
    }

    pub fn help(mut self, help: &'static str) -> Self {
        self.slot.help = help;
        self
    }

    pub fn choices(mut self, choices: &'static [&'static str]) -> Self {
        self.slot.choices = choices;
        self
    }

    pub fn complete(mut self, values: impl Fn(&str) -> Vec<String> + 'static) -> Self {
        self.slot.complete = Some(Box::new(values));
        self
    }

    #[doc(hidden)]
    pub fn slot(mut self, field: &str) -> Slot {
        self.slot.name = field.trim_start_matches("r#").replace('_', "-");
        self.slot
    }
}

fn parse<T: FromStr<Err: Display> + 'static>(text: &str) -> Result<Value, String> {
    match text.parse::<T>() {
        Ok(value) => Ok(Box::new(value)),
        Err(error) => Err(error.to_string()),
    }
}

fn parse_some<T: FromStr<Err: Display> + 'static>(text: &str) -> Result<Value, String> {
    match text.parse::<T>() {
        Ok(value) => Ok(Box::new(Some(value))),
        Err(error) => Err(error.to_string()),
    }
}

impl<T: FromStr<Err: Display> + Display + 'static> Flag<T> {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(default: T) -> Self {
        let shown = default.to_string();
        let mut flag = Self::of::<T>(Some(Box::new(default)), parse::<T>);
        flag.slot.default = (!matches!(shown.as_str(), "" | "0" | "false")).then_some(shown);
        flag
    }
}

impl<T: FromStr<Err: Display> + 'static> Flag<T> {
    pub fn required() -> Self {
        let mut flag = Self::of::<T>(None, parse::<T>);
        flag.slot.required = true;
        flag
    }
}

impl<T: FromStr<Err: Display> + 'static> Flag<Option<T>> {
    pub fn optional() -> Self {
        Self::of::<T>(Some(Box::new(None::<T>)), parse_some::<T>)
    }
}

impl Flag<bool> {
    pub fn switch() -> Self {
        Self::new(false)
    }
}

#[macro_export]
macro_rules! flags {
    ($(#[$meta:meta])* $vis:vis struct $name:ident {
        $($field_vis:vis $field:ident: $type:ty = $flag:expr),* $(,)?
    }) => {
        $(#[$meta])*
        $vis struct $name {
            $($field_vis $field: $type),*
        }

        impl $crate::Flags for $name {
            fn slots() -> ::std::vec::Vec<$crate::Slot> {
                ::std::vec![$({
                    let flag: $crate::Flag<$type> = $flag;
                    flag.slot(::std::stringify!($field))
                }),*]
            }

            #[allow(unused_mut, unused_variables)]
            fn from_slots(slots: ::std::vec::Vec<$crate::Slot>) -> ::std::option::Option<Self> {
                let mut slots = slots.into_iter();
                ::std::option::Option::Some(Self {
                    $($field: slots.next()?.take::<$type>()?),*
                })
            }
        }
    };
}

#[macro_export]
macro_rules! choices {
    ($(#[$meta:meta])* $vis:vis enum $name:ident {
        $($variant:ident = $text:literal),+ $(,)?
    }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        $vis enum $name {
            $($variant),+
        }

        impl $name {
            pub const CHOICES: &'static [&'static str] = &[$($text),+];
        }

        impl ::std::fmt::Display for $name {
            fn fmt(&self, f: &mut ::std::fmt::Formatter<'_>) -> ::std::fmt::Result {
                f.pad(match self {
                    $(Self::$variant => $text),+
                })
            }
        }

        impl ::std::str::FromStr for $name {
            type Err = ::std::string::String;

            fn from_str(text: &str) -> ::std::result::Result<Self, Self::Err> {
                match text {
                    $($text => ::std::result::Result::Ok(Self::$variant),)+
                    _ => ::std::result::Result::Err(::std::format!(
                        "must be one of {}",
                        Self::CHOICES.join(", ")
                    )),
                }
            }
        }
    };
}
