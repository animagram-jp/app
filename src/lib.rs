#![no_std]
#![cfg_attr(
    all(target_arch = "wasm32", target_feature = "atomics"),
    feature(stdarch_wasm_atomic_wait)
)]

extern crate alloc;
extern crate core;
#[cfg(all(
    target_arch = "wasm32",
    feature = "file_store",
    not(target_feature = "atomics"),
    not(test)
))]
compile_error!("feature `file_store` on wasm32 requires -Ctarget-feature=+atomics");
#[cfg(not(any(feature = "calendar", feature = "coc7th")))]
compile_error!("either feature `calendar` or `coc7th` is required");
#[cfg(any(test, not(target_arch = "wasm32")))]
extern crate std;

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};
use core::fmt::{self, Display, Formatter};
#[cfg(all(test, not(target_arch = "wasm32")))]
use core::future::Future;
#[cfg(all(target_arch = "wasm32", not(test)))]
use core::panic::PanicInfo;

#[cfg(any(feature = "calendar", feature = "coc7th"))]
use arbitrary_int::{i10, traits::Integer, u9};
#[cfg(any(feature = "calendar", feature = "coc7th"))]
use serde_json::Value;

#[cfg(feature = "credential")]
use crate::credential::CredentialError;
#[cfg(feature = "meet")]
use crate::server::meet::MeetError;
#[cfg(feature = "sync")]
use crate::server::sync::SyncError;
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
use crate::server::{account::AccountError, http::HttpError, session::SessionError};
#[cfg(feature = "vault")]
use crate::vault::VaultError;
use crate::{
    arena::{ArenaError, PanicError},
    file_store::FileStoreError,
};

pub mod arena;
pub mod bit;
#[cfg(feature = "calendar")]
pub mod calendar;
#[cfg(feature = "coc7th")]
pub mod coc7th;
#[cfg(feature = "credential")]
pub mod credential;
pub mod event;
pub mod file_store;
pub mod host;
#[cfg(feature = "meet")]
pub mod meet;
pub mod object;
pub mod queue;
pub mod server;
#[cfg(feature = "sync")]
pub mod sync;
pub mod time;
#[cfg(feature = "vault")]
pub mod vault;

#[cfg(target_arch = "wasm32")]
use talc::{sync::lock_api_05::TalcLock, wasm::*};

#[cfg(target_arch = "wasm32")]
#[global_allocator]
static ALLOCATOR: TalcLock<spinning_top::RawSpinlock, WasmGrowAndClaim, WasmBinning> =
    TalcLock::new(WasmGrowAndClaim);

#[cfg(all(target_arch = "wasm32", not(test)))]
#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    use alloc::format;
    use core::arch::wasm32::unreachable;

    use crate::{
        arena::PanicError,
        host::{Command, emit, report_error},
    };

    let location = match info.location() {
        Some(location) => format!("{}:{}", location.file(), location.line()),
        None => String::from("unknown"),
    };

    report_error(Error::Panic(PanicError { location, message: format!("{}", info.message()) }));
    let mut frame = Vec::new();
    Command::Reload.encode(&mut frame);
    let _ = emit(&frame);

    unreachable()
}

macro_rules! enumerate {
    ($(#[$meta:meta])* $vis:vis $name:ident($value:ty) { $($variant:ident),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
        #[repr(u8)]
        $vis enum $name {
            $($variant),+
        }

        impl $name {
            pub const LIST: &'static [Self] = &[$(Self::$variant),+];
        }

        impl $crate::bit::Zero for $name {
            const ZERO: Self = Self::LIST[0];
        }

        impl $crate::bit::Bits for $name {
            type Value = $value;
        }

        impl From<$value> for $name {
            fn from(value: $value) -> Self {
                match Self::LIST.get(::arbitrary_int::traits::Integer::as_usize(value)) {
                    Some(item) => *item,
                    None => <Self as $crate::bit::Zero>::ZERO,
                }
            }
        }

        impl From<$name> for $value {
            fn from(item: $name) -> Self {
                ::arbitrary_int::traits::Integer::masked_new(item as u8)
            }
        }

        const _: () = assert!(
            $name::LIST.len() <= 1 << <$value as ::arbitrary_int::traits::Integer>::BITS
        );
    };
}
pub(crate) use enumerate;

pub trait WireError {
    fn identifiers(&self, path: &mut Vec<u16>);
    fn detail(&self) -> String;
}

macro_rules! wire_error {
    ($name:ident { $($(#[$meta:meta])* $variant:ident($inner:ty) = $identifier:expr),+ $(,)? }) => {
        #[derive(Debug, PartialEq)]
        pub enum $name {
            $($(#[$meta])* $variant($inner)),+
        }

        impl ::core::fmt::Display for $name {
            fn fmt(&self, f: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
                ::core::write!(f, "{:?}", self)
            }
        }

        impl $crate::WireError for $name {
            fn identifiers(&self, path: &mut ::alloc::vec::Vec<u16>) {
                match self {
                    $($(#[$meta])* $name::$variant(error) => {
                        path.push($identifier);
                        $crate::WireError::identifiers(error, path);
                    })+
                }
            }

            fn detail(&self) -> ::alloc::string::String {
                match self {
                    $($(#[$meta])* $name::$variant(error) => $crate::WireError::detail(error)),+
                }
            }
        }
    };
}

#[derive(Debug, PartialEq)]
pub enum FrameError {
    Decode,
}

impl Display for FrameError {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}", self)
    }
}

impl WireError for FrameError {
    fn identifiers(&self, path: &mut Vec<u16>) {
        path.push(match self {
            FrameError::Decode => 1,
        });
    }

    fn detail(&self) -> String {
        self.to_string()
    }
}

wire_error! {
    Error {
        Frame(FrameError) = 1,
        Arena(ArenaError) = 2,
        Panic(PanicError) = 3,
        FileStore(FileStoreError) = 4,
        #[cfg(feature = "credential")]
        Credential(CredentialError) = 5,
        #[cfg(feature = "vault")]
        Vault(VaultError) = 6,
        #[cfg(all(feature = "server", not(target_arch = "wasm32")))]
        Http(HttpError) = 7,
        #[cfg(all(feature = "server", not(target_arch = "wasm32")))]
        Session(SessionError) = 8,
        #[cfg(all(feature = "server", not(target_arch = "wasm32")))]
        Account(AccountError) = 9,
        #[cfg(feature = "meet")]
        Meet(MeetError) = 10,
        #[cfg(feature = "sync")]
        Sync(SyncError) = 11,
    }
}

impl Output for Error {
    fn encode(&self, output: &mut Vec<u8>) {
        let mut path = Vec::new();
        self.identifiers(&mut path);
        (path.len() as u8).encode(output);
        for identifier in path {
            identifier.encode(output);
        }
        str::encode(&self.detail(), output);
    }
}

pub trait Input<'a, E: 'a = u8>: Sized {
    fn decode(input: &mut &'a [E]) -> Option<Self>;

    fn from_bytes(bytes: &'a [u8]) -> Result<Self, FrameError>
    where
        Self: Input<'a>,
    {
        parse(bytes).ok_or(FrameError::Decode)
    }
}

pub trait Output {
    fn encode(&self, output: &mut Vec<u8>);

    fn to_bytes(&self) -> Vec<u8> {
        let mut output = Vec::new();
        self.encode(&mut output);
        output
    }
}

fn take<'a>(input: &mut &'a [u8], count: usize) -> Option<&'a [u8]> {
    let (head, tail) = input.split_at_checked(count)?;
    *input = tail;
    Some(head)
}

macro_rules! scalar {
    ($($type:ty),*) => {$(
        impl Input<'_> for $type {
            fn decode(input: &mut &[u8]) -> Option<Self> {
                Some(<$type>::from_le_bytes(take(input, size_of::<$type>())?.try_into().ok()?))
            }
        }

        impl Output for $type {
            fn encode(&self, output: &mut Vec<u8>) {
                output.extend_from_slice(&self.to_le_bytes());
            }
        }
    )*};
}

scalar!(u8, u16, u32, u64, u128, i8, i16, i32, f32, f64);

#[cfg(any(feature = "calendar", feature = "coc7th"))]
macro_rules! json_integer {
    ($($type:ty),*) => {$(
        impl Input<'_, Value> for $type {
            fn decode(input: &mut &[Value]) -> Option<Self> {
                let (head, tail) = input.split_first()?;
                let number = head.as_number()?.as_i128()?;
                *input = tail;
                (<$type>::MIN.as_i128()..=<$type>::MAX.as_i128())
                    .contains(&number)
                    .then(|| <$type>::masked_new(number))
            }
        }
    )*};
}

#[cfg(any(feature = "calendar", feature = "coc7th"))]
json_integer!(u8, u16, i8, i16, u9, i10);

impl<'a, E: 'a, A: Input<'a, E>, B: Input<'a, E>, C: Input<'a, E>> Input<'a, E> for (A, B, C) {
    fn decode(input: &mut &'a [E]) -> Option<Self> {
        Some((A::decode(input)?, B::decode(input)?, C::decode(input)?))
    }
}

impl<A: Output, B: Output, C: Output> Output for (A, B, C) {
    fn encode(&self, output: &mut Vec<u8>) {
        self.0.encode(output);
        self.1.encode(output);
        self.2.encode(output);
    }
}

macro_rules! wire_enum {
    ($($repr:ty: $($type:ty),+);+ $(;)?) => {$($(
        impl Output for $type {
            fn encode(&self, output: &mut Vec<u8>) {
                (*self as $repr).encode(output);
            }
        }
    )+)+};
}
pub(crate) use wire_enum;

impl<'a, T: Input<'a>> Input<'a> for Vec<T> {
    fn decode(input: &mut &'a [u8]) -> Option<Self> {
        let count = usize::from(u16::decode(input)?);
        (0..count).map(|_| T::decode(input)).collect()
    }
}

impl Input<'_> for String {
    fn decode(input: &mut &[u8]) -> Option<Self> {
        String::from_utf8(Vec::<u8>::decode(input)?).ok()
    }
}

impl<'a> Input<'a> for &'a [u8] {
    fn decode(input: &mut &'a [u8]) -> Option<Self> {
        let count = usize::from(u16::decode(input)?);
        take(input, count)
    }
}

impl<'a> Input<'a> for &'a str {
    fn decode(input: &mut &'a [u8]) -> Option<Self> {
        core::str::from_utf8(<&[u8]>::decode(input)?).ok()
    }
}

impl<const N: usize> Input<'_> for [u8; N] {
    fn decode(input: &mut &[u8]) -> Option<Self> {
        take(input, N)?.try_into().ok()
    }
}

impl<const N: usize> Output for [u8; N] {
    fn encode(&self, output: &mut Vec<u8>) {
        output.extend_from_slice(self);
    }
}

impl<T: Output> Output for [T] {
    fn encode(&self, output: &mut Vec<u8>) {
        u16::try_from(self.len()).expect("slice length exceeds u16").encode(output);
        for item in self {
            item.encode(output);
        }
    }
}

impl Output for str {
    fn encode(&self, output: &mut Vec<u8>) {
        self.as_bytes().encode(output);
    }
}

pub trait Decimal: Sized {
    fn from_f64(value: f64) -> Self;
    fn to_f64(&self) -> f64;
}

const FRACTION_UNIT: u64 = 1000;
const FRACTION_WIDTH: usize = 3;

impl<T: Decimal> Input<'_> for T {
    fn decode(input: &mut &[u8]) -> Option<Self> {
        let (whole, rest) = input.split_at_checked(count_leading_digits(input))?;
        let (fraction, rest) = match rest.split_first() {
            Some((b'.', tail)) => tail.split_at_checked(count_leading_digits(tail))?,
            _ => (&[][..], rest),
        };
        if whole.is_empty() && fraction.is_empty() {
            return None;
        }
        *input = rest;
        let mantissa = whole
            .iter()
            .chain(fraction)
            .fold(0.0, |sum, &byte| sum * 10.0 + f64::from(byte - b'0'));
        let scale = fraction.iter().fold(1.0, |scale, _| scale * 10.0);
        Some(T::from_f64(mantissa / scale))
    }
}

impl<T: Decimal> Output for T {
    fn encode(&self, output: &mut Vec<u8>) {
        let value = self.to_f64();
        let scaled = if value.is_finite() {
            libm::round(libm::fabs(value) * FRACTION_UNIT as f64) as u64
        } else {
            0
        };
        if scaled != 0 && value.is_sign_negative() {
            output.push(b'-');
        }
        push_decimal(output, scaled / FRACTION_UNIT, 1);
        let mut fraction = scaled % FRACTION_UNIT;
        if fraction == 0 {
            return;
        }
        let mut width = FRACTION_WIDTH;
        while fraction.is_multiple_of(10) {
            fraction /= 10;
            width -= 1;
        }
        output.push(b'.');
        push_decimal(output, fraction, width);
    }
}

fn count_leading_digits(bytes: &[u8]) -> usize {
    bytes.iter().take_while(|byte| byte.is_ascii_digit()).count()
}

fn push_decimal(output: &mut Vec<u8>, mut value: u64, width: usize) {
    let mut digits = [b'0'; 20];
    let mut start = digits.len();
    while value > 0 || digits.len() - start < width {
        start -= 1;
        digits[start] = b'0' + (value % 10) as u8;
        value /= 10;
    }
    output.extend_from_slice(&digits[start..]);
}

pub fn parse<'a, T: Input<'a>>(source: &'a [u8]) -> Option<T> {
    let mut rest = source;
    let value = T::decode(&mut rest)?;
    rest.is_empty().then_some(value)
}

pub fn stringify<T: Output + ?Sized>(value: &T) -> String {
    let mut output = Vec::new();
    value.encode(&mut output);
    String::from_utf8(output).unwrap_or_default()
}

#[cfg(any(feature = "calendar", feature = "coc7th"))]
pub mod json {
    use alloc::{string::String, vec::Vec};
    use core::{
        fmt::{self, Formatter},
        option::Option::Some,
        primitive::{bool, f64, i64, str, u8, u16, u64, usize},
        result::Result::{self, Err, Ok},
    };

    use serde_core::de::{
        Deserialize, Deserializer, Error, Expected, MapAccess, SeqAccess, Visitor,
    };
    use serde_json::{Map, Number, Value, from_slice};

    struct Json(Value);

    struct Key(String);

    struct JsonVisitor;

    struct KeyVisitor;

    fn fit<E: Error>(length: usize, expected: &dyn Expected) -> Result<(), E> {
        match u16::try_from(length) {
            Ok(_) => Ok(()),
            Err(_) => Err(E::invalid_length(length, expected)),
        }
    }

    impl<'a> Visitor<'a> for JsonVisitor {
        type Value = Json;

        fn expecting(&self, f: &mut Formatter<'_>) -> fmt::Result {
            f.write_str("JSON whose lengths fit u16")
        }

        fn visit_unit<E: Error>(self) -> Result<Json, E> {
            Ok(Json(Value::Null))
        }

        fn visit_bool<E: Error>(self, value: bool) -> Result<Json, E> {
            Ok(Json(Value::Bool(value)))
        }

        fn visit_i64<E: Error>(self, value: i64) -> Result<Json, E> {
            Ok(Json(Value::Number(Number::from(value))))
        }

        fn visit_u64<E: Error>(self, value: u64) -> Result<Json, E> {
            Ok(Json(Value::Number(Number::from(value))))
        }

        fn visit_f64<E: Error>(self, value: f64) -> Result<Json, E> {
            Ok(Json(Number::from_f64(value).map_or(Value::Null, Value::Number)))
        }

        fn visit_str<E: Error>(self, value: &str) -> Result<Json, E> {
            fit(value.len(), &self)?;
            Ok(Json(Value::String(String::from(value))))
        }

        fn visit_seq<A: SeqAccess<'a>>(self, mut sequence: A) -> Result<Json, A::Error> {
            let mut items = Vec::new();
            while let Some(Json(item)) = sequence.next_element()? {
                items.push(item);
                fit(items.len(), &self)?;
            }
            Ok(Json(Value::Array(items)))
        }

        fn visit_map<A: MapAccess<'a>>(self, mut map: A) -> Result<Json, A::Error> {
            let mut entries = Map::new();
            while let Some((Key(key), Json(value))) = map.next_entry()? {
                entries.insert(key, value);
                fit(entries.len(), &self)?;
            }
            Ok(Json(Value::Object(entries)))
        }
    }

    impl<'a> Visitor<'a> for KeyVisitor {
        type Value = Key;

        fn expecting(&self, f: &mut Formatter<'_>) -> fmt::Result {
            f.write_str("a key whose length fits u16")
        }

        fn visit_str<E: Error>(self, value: &str) -> Result<Key, E> {
            fit(value.len(), &self)?;
            Ok(Key(String::from(value)))
        }
    }

    impl<'a> Deserialize<'a> for Json {
        fn deserialize<D: Deserializer<'a>>(deserializer: D) -> Result<Self, D::Error> {
            deserializer.deserialize_any(JsonVisitor)
        }
    }

    impl<'a> Deserialize<'a> for Key {
        fn deserialize<D: Deserializer<'a>>(deserializer: D) -> Result<Self, D::Error> {
            deserializer.deserialize_str(KeyVisitor)
        }
    }

    /// ```
    /// # use app::json::parse;
    /// let text = |bytes: usize| format!("[\"{}\"]", "a".repeat(bytes));
    /// assert_eq!(parse(text(65535).as_bytes()).unwrap()[0].as_str().unwrap().len(), 65535);
    /// assert!(parse(text(65536).as_bytes()).is_err());
    /// ```
    pub fn parse(source: &[u8]) -> Result<Value, serde_json::Error> {
        from_slice(source).map(|Json(value)| value)
    }

    #[cfg(test)]
    mod tests {
        use alloc::{format, string::String};

        use serde_json::{Value, from_slice, to_string};

        use super::parse;
        use crate::Rng;

        const MAX: usize = u16::MAX as usize;

        fn fits(value: &Value) -> bool {
            match value {
                Value::String(text) => text.len() <= MAX,
                Value::Array(items) => items.len() <= MAX && items.iter().all(fits),
                Value::Object(entries) => {
                    entries.len() <= MAX
                        && entries.iter().all(|(key, value)| key.len() <= MAX && fits(value))
                }
                _ => true,
            }
        }

        fn long_string(rng: &mut Rng) -> String {
            let (unit, bytes) =
                [("a", 1), ("日", 3), ("\\u3042", 3), ("😀", 4), ("\\n", 1)][rng.below(5)];
            format!("\"{}\"", unit.repeat(MAX / bytes + rng.below(2)))
        }

        fn long(rng: &mut Rng) -> String {
            let count = MAX + rng.below(2);
            match rng.below(4) {
                0 => long_string(rng),
                1 => format!("{{{}:0}}", long_string(rng)),
                2 => format!("[{}0]", "0,".repeat(count - 1)),
                _ => {
                    let last = if rng.chance(50) { 0 } else { count - 1 };
                    let entries: String = (0..count - 1).map(|i| format!("\"{i}\":0,")).collect();
                    format!("{{{entries}\"{last}\":1}}")
                }
            }
        }

        fn write(rng: &mut Rng, depth: usize, text: &mut String) {
            match rng.below(if depth == 0 { 6 } else { 8 }) {
                0 => text.push_str("null"),
                1 => text.push_str(["true", "false"][rng.below(2)]),
                2 => text.push_str(&format!("{}", rng.next_u64() as i64)),
                3 => text.push_str(["18446744073709551615", "-0.25", "1e9", "1e400"][rng.below(4)]),
                4 => text.push_str(&to_string(&rng.string()).unwrap()),
                5 => text.push_str(&long(rng)),
                6 => {
                    text.push('[');
                    for i in 0..rng.below(4) {
                        text.push_str(if i == 0 { "" } else { "," });
                        write(rng, depth - 1, text);
                    }
                    text.push(']');
                }
                _ => {
                    text.push('{');
                    for i in 0..rng.below(4) {
                        text.push_str(if i == 0 { "" } else { "," });
                        text.push_str(&to_string(&rng.string()).unwrap());
                        text.push(':');
                        write(rng, depth - 1, text);
                    }
                    text.push('}');
                }
            }
        }

        #[test]
        fn parse_reads_what_serde_json_reads_when_every_length_fits_u16() {
            let (mut read, mut rejected, mut broken) = (0, 0, 0);
            for seed in 0..600 {
                let mut rng = Rng::new(seed);
                let mut text = String::new();
                write(&mut rng, 3, &mut text);
                let mut bytes = text.into_bytes();
                if rng.chance(10) {
                    bytes.truncate(rng.below(bytes.len()));
                }
                let plain = from_slice::<Value>(&bytes).ok();
                let expected = plain.clone().filter(fits);
                assert!(parse(&bytes).ok() == expected, "seed {seed}");
                match (plain, expected) {
                    (_, Some(_)) => read += 1,
                    (Some(_), None) => rejected += 1,
                    (None, None) => broken += 1,
                }
            }
            assert!(read > 100 && rejected > 20 && broken > 20, "{read} {rejected} {broken}");
        }
    }
}

bit::field! {
    /// ```
    /// # use app::{Version, parse, stringify};
    /// let version = Version([12, 3, 1]);
    /// assert_eq!(stringify(&version), "01030c");
    /// assert_eq!(parse::<Version>(b"01030c"), Some(version));
    /// assert!(Version([255, 0, 0]) < Version([0, 1, 0]));
    /// assert_eq!(parse::<Version>(b"1.3.12"), None);
    /// assert_eq!(parse::<Version>(b"01030C"), None);
    /// assert_eq!(parse::<Version>(b"1030c"), None);
    /// ```
    pub Version([u8; 3]),
}

pub const VERSION: Version = {
    let (Ok(patch), Ok(minor), Ok(major)) = (
        u8::from_str_radix(env!("CARGO_PKG_VERSION_PATCH"), 10),
        u8::from_str_radix(env!("CARGO_PKG_VERSION_MINOR"), 10),
        u8::from_str_radix(env!("CARGO_PKG_VERSION_MAJOR"), 10),
    ) else {
        panic!()
    };
    Version([patch, minor, major])
};

impl Version {
    /// ```
    /// # use app::Version;
    /// let version = Version([5, 2, 1]);
    /// let versions =
    ///     [Version([9, 1, 1]), Version([3, 2, 1]), Version([7, 2, 1]), Version([8, 2, 2])];
    /// assert_eq!(version.find(&versions), Version([7, 2, 1]));
    /// assert_eq!(version.find(&versions[..1]), Version([5, 2, 1]));
    /// assert_eq!(version.find(&[]), Version([5, 2, 1]));
    /// ```
    pub fn find(self, versions: &[Self]) -> Self {
        versions.iter().copied().filter(|found| found.0[1..] == self.0[1..]).max().unwrap_or(self)
    }
}

impl Input<'_> for Version {
    fn decode(input: &mut &[u8]) -> Option<Self> {
        let digits: [u8; 6] = Input::decode(input)?;
        if !digits.iter().all(|digit| matches!(digit, b'0'..=b'9' | b'a'..=b'f')) {
            return None;
        }
        let value = u32::from_str_radix(str::from_utf8(&digits).ok()?, 16).ok()?;
        let [patch, minor, major, _] = value.to_le_bytes();
        Some(Self([patch, minor, major]))
    }
}

impl Output for Version {
    fn encode(&self, output: &mut Vec<u8>) {
        let [patch, minor, major] = self.0;
        let value = u32::from_le_bytes([patch, minor, major, 0]);
        output.extend_from_slice(format!("{value:06x}").as_bytes());
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    En(En),
    Ja,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum En {
    Gb,
    Us,
}

impl Language {
    pub fn list() -> &'static [Self] {
        &[Self::En(En::Gb), Self::Ja]
    }

    pub fn number(self) -> u16 {
        match self {
            Self::En(_) => 1,
            Self::Ja => 2,
        }
    }

    pub fn display(self) -> (&'static str, &'static str) {
        match self {
            Self::En(En::Gb) => ("en-GB", "English"),
            Self::En(En::Us) => ("en-US", "English"),
            Self::Ja => ("ja", "日本語"),
        }
    }
}

enumerate! {
    pub ColorScheme(u8) {
        Other,
        LightLessContrast,
        Light,
        LightMoreContrast,
        DarkLessContrast,
        Dark,
        DarkMoreContrast,
    }
}

impl ColorScheme {
    pub fn list() -> &'static [Self] {
        &Self::LIST[1..]
    }

    pub fn number(self) -> u16 {
        u16::from(u8::from(self))
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Other => "",
            Self::LightLessContrast => "light-less-contrast",
            Self::Light => "light",
            Self::LightMoreContrast => "light-more-contrast",
            Self::DarkLessContrast => "dark-less-contrast",
            Self::Dark => "dark",
            Self::DarkMoreContrast => "dark-more-contrast",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::list().iter().copied().find(|scheme| scheme.name() == name)
    }
}

#[cfg(test)]
mod decimal_tests {
    use alloc::{format, string::String};

    use super::*;
    use crate::Rng;

    struct Sample(f64);

    impl Decimal for Sample {
        fn from_f64(value: f64) -> Self {
            Self(value)
        }

        fn to_f64(&self) -> f64 {
            self.0
        }
    }

    fn number(source: &str) -> Option<f64> {
        parse::<Sample>(source.as_bytes()).map(|Sample(value)| value)
    }

    #[test]
    fn random_decimal_text_agrees_with_std_and_survives_a_round_trip() {
        for seed in 0..2000 {
            let mut rng = Rng::new(seed);
            let digits = |rng: &mut Rng, count: usize| -> String {
                (0..count).map(|_| char::from(b'0' + rng.below(10) as u8)).collect()
            };
            let whole_digits = rng.below(5);
            let whole = digits(&mut rng, whole_digits);
            let dot = rng.chance(70);
            let fraction_digits = rng.below(7);
            let fraction = if dot { digits(&mut rng, fraction_digits) } else { String::new() };
            let source = format!("{whole}{}{fraction}", if dot { "." } else { "" });
            if whole.is_empty() && fraction.is_empty() {
                assert_eq!(number(&source), None, "{source:?}");
                continue;
            }
            let expected = format!(
                "{}.{}",
                if whole.is_empty() { "0" } else { &whole },
                if fraction.is_empty() { "0" } else { &fraction }
            )
            .parse::<f64>()
            .unwrap();
            assert_eq!(number(&source), Some(expected), "{source:?}");

            let signed =
                if rng.chance(50) { -expected } else { expected } + rng.below(1000) as f64 / 7000.0;
            let written = stringify(&Sample(signed));
            let parsed = written.trim_start_matches('-').parse::<f64>().unwrap();
            assert!((parsed - signed.abs()).abs() <= 0.0005 + 1e-9, "{signed} -> {written}");
            assert_eq!(
                written.starts_with('-'),
                signed < 0.0 && parsed != 0.0,
                "{signed} -> {written}"
            );
            assert_eq!(number(written.trim_start_matches('-')), Some(parsed), "{written}");
            assert_eq!(stringify(&Sample(if signed < 0.0 { -parsed } else { parsed })), written);
        }
    }

    #[test]
    fn decode_rejects_non_decimal_text() {
        for source in ["", ".", "-1", "+1", "1e3", "1.2.3", "abc", " 1", "1 ", "NaN", "inf"] {
            assert_eq!(number(source), None, "{source:?}");
        }
    }

    #[test]
    fn decode_approximates_beyond_f64_precision() {
        assert_eq!(number("9007199254740993"), Some(9007199254740992.0));
        let tiny = number("0.000000000000000000000001").unwrap();
        assert!((tiny - 1e-24).abs() < 1e-36);
    }

    #[test]
    fn decode_advances_the_cursor_only_on_success() {
        let mut rest: &[u8] = b"1.75rem";
        assert_eq!(Sample::decode(&mut rest).map(|Sample(value)| value), Some(1.75));
        assert_eq!(rest, b"rem");
        let mut rest: &[u8] = b"1.2.3";
        assert_eq!(Sample::decode(&mut rest).map(|Sample(value)| value), Some(1.2));
        assert_eq!(rest, b".3");
        let mut rest: &[u8] = b"rem";
        assert!(Sample::decode(&mut rest).is_none());
        assert_eq!(rest, b"rem");
    }

    struct Head<'a>(&'a [u8]);

    impl<'a> Input<'a> for Head<'a> {
        fn decode(input: &mut &'a [u8]) -> Option<Self> {
            let count = u8::decode(input)? as usize;
            Some(Self(take(input, count)?))
        }
    }

    #[test]
    fn a_borrowing_type_outlives_the_cursor() {
        let frame: &[u8] = b"\x03abcrest";
        let head = {
            let mut rest = frame;
            let head = Head::decode(&mut rest).unwrap();
            assert_eq!(rest, b"rest");
            head
        };
        assert_eq!(head.0, b"abc");
        assert_eq!(parse::<Head>(b"\x02ab").map(|head| head.0), Some(&b"ab"[..]));
        assert_eq!(parse::<Head>(b"\x02abc").map(|head| head.0), None);
        assert!(Head::decode(&mut &b"\x05ab"[..]).is_none());
    }

    #[test]
    fn encode_rounds_to_three_fraction_digits() {
        assert_eq!(stringify(&Sample(1.23456)), "1.235");
        assert_eq!(stringify(&Sample(0.0004)), "0");
        assert_eq!(stringify(&Sample(f64::NAN)), "0");
        assert_eq!(stringify(&Sample(f64::INFINITY)), "0");
    }

    #[test]
    fn slices_round_trip_at_u16_count() {
        let fits = alloc::vec![7u8; usize::from(u16::MAX)];
        assert_eq!(parse::<Vec<u8>>(&fits.to_bytes()), Some(fits));
    }

    #[test]
    #[should_panic(expected = "slice length exceeds u16")]
    fn slices_over_u16_count_panic() {
        alloc::vec![7u8; usize::from(u16::MAX) + 1].to_bytes();
    }
}

#[cfg(test)]
mod error_tests {
    use alloc::{string::String, vec, vec::Vec};

    use super::*;

    #[test]
    fn every_error_has_a_stable_wire_path_and_detail() {
        let message = || String::from("m");
        let mut cases: Vec<(Error, Vec<u16>, &str)> = vec![
            (Error::Frame(FrameError::Decode), vec![1, 1], "Decode"),
            (Error::Arena(ArenaError::CommandOverflow), vec![2, 1], ""),
            (
                Error::Panic(PanicError { location: String::from("a.rs:1"), message: message() }),
                vec![3, 1],
                "a.rs:1: m",
            ),
        ];
        cases.extend([
            (Error::FileStore(FileStoreError::InvalidState(message())), vec![4, 1], "m"),
            (Error::FileStore(FileStoreError::QuotaExceeded(message())), vec![4, 2], "m"),
            (Error::FileStore(FileStoreError::Unsupported(message())), vec![4, 3], "m"),
            (Error::FileStore(FileStoreError::InvalidName(message())), vec![4, 4], "m"),
            (Error::FileStore(FileStoreError::Unknown(message())), vec![4, 5], "m"),
            (Error::FileStore(FileStoreError::NotFound(message())), vec![4, 6], "m"),
            (Error::FileStore(FileStoreError::NoModificationAllowed(message())), vec![4, 7], "m"),
        ]);
        #[cfg(all(feature = "server", not(target_arch = "wasm32")))]
        cases.extend([
            (Error::Http(HttpError::RequestLine), vec![7, 1], "RequestLine"),
            (Error::Http(HttpError::HeaderTooLarge), vec![7, 6], "HeaderTooLarge"),
            (Error::Session(SessionError::Frame(FrameError::Decode)), vec![8, 2, 1], "Decode"),
            (Error::Session(SessionError::Record(4)), vec![8, 4], "session record 4"),
            (Error::Account(AccountError::Email(CredentialError::Email)), vec![9, 1, 1], "Email"),
            (Error::Account(AccountError::AlreadyRegistered), vec![9, 5], "AlreadyRegistered"),
            (Error::Account(AccountError::Record(3)), vec![9, 7], "account record 3"),
        ]);
        #[cfg(feature = "meet")]
        cases.extend([
            (Error::Meet(MeetError::Payload(1)), vec![10, 2], "Payload(1)"),
            (Error::Meet(MeetError::SelfAddressed), vec![10, 3], "SelfAddressed"),
            (Error::Meet(MeetError::Full(2)), vec![10, 4], "Full(2)"),
        ]);
        #[cfg(feature = "sync")]
        cases.extend([
            (Error::Sync(SyncError::Store(message())), vec![11, 2], "m"),
            (Error::Sync(SyncError::Record(9)), vec![11, 3], "sync record 9"),
            (Error::Sync(SyncError::Ciphertext(1)), vec![11, 4], "Ciphertext(1)"),
        ]);
        #[cfg(feature = "credential")]
        cases.extend([
            (Error::Credential(CredentialError::Email), vec![5, 1], "Email"),
            (Error::Credential(CredentialError::Password), vec![5, 2], "Password"),
            (Error::Credential(CredentialError::Parameters), vec![5, 3], "Parameters"),
        ]);
        #[cfg(feature = "vault")]
        cases.extend([
            (Error::Vault(VaultError::Length(1)), vec![6, 2], "Length(1)"),
            (Error::Vault(VaultError::Integrity), vec![6, 3], "Integrity"),
        ]);
        for (error, path, detail) in cases {
            let mut actual = Vec::new();
            error.identifiers(&mut actual);
            assert_eq!(actual, path, "{error}");
            assert_eq!(error.detail(), detail, "{error}");
        }
    }
}

#[cfg(test)]
fn digest(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xCBF2_9CE4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01B3)
    })
}

#[cfg(all(test, not(target_arch = "wasm32")))]
fn block_on<F: Future>(future: F) -> F::Output {
    use core::{
        pin::pin,
        task::{Context, Poll, Waker},
    };

    let mut future = pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    loop {
        if let Poll::Ready(output) = future.as_mut().poll(&mut context) {
            return output;
        }
    }
}

#[cfg(test)]
struct Rng(u64);

#[cfg(test)]
impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xD1B5_4A32_D192_ED03)
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, bound: usize) -> usize {
        (self.next_u64() >> 11) as usize % bound
    }

    fn chance(&mut self, percent: u64) -> bool {
        self.next_u64() % 100 < percent
    }

    fn bytes(&mut self, length: usize) -> Vec<u8> {
        (0..length).map(|_| self.next_u64() as u8).collect()
    }

    fn string(&mut self) -> String {
        let letters = ['a', 'Z', 'é', '日', '😀', ' ', '\0'];
        let length = self.below(10);
        (0..length).map(|_| letters[self.below(letters.len())]).collect()
    }

    fn id(&mut self) -> host::dom::Id {
        use host::dom;

        let depth = self.below(5);
        let segments: Vec<(dom::Tag, u16)> = (0..depth)
            .map(|_| {
                let tag = dom::Tag::from(self.below(24) as u8);
                let number = if self.chance(50) { self.next_u64() as u16 } else { 0 };
                (tag, number)
            })
            .collect();
        dom::Id::new(&segments)
    }
}
