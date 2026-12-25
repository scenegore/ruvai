//! Darwin's printf rendering, on top of the host's.
//!
//! Darwin's vfprintf (FreeBSD's) prints a NaN with no sign at all: not the
//! sign bit, and not a '+' or ' ' flag. glibc prints "-nan" for a NaN with its
//! sign bit set, which is every NaN x86's 0/0 makes. A format that formats a
//! NaN, or a `long double` that is Darwin's `double`, is rendered here one
//! conversion at a time, each through the host with the sign taken off and the
//! `L` dropped; every other format goes to the host whole.

use std::ffi::{CStr, VaList, c_char, c_int, c_void};
use std::ops::Range;

/// Darwin's arm64 `long double` is `double`; this host's may not be.
const LONG_DOUBLE_IS_DOUBLE: bool = cfg!(target_arch = "aarch64");

unsafe extern "C" {
    #[link_name = "vasprintf"]
    fn host_vasprintf(out: *mut *mut c_char, format: *const c_char, ap: VaList) -> c_int;
    #[link_name = "vsnprintf"]
    fn host_vsnprintf(b: *mut c_char, size: usize, format: *const c_char, ap: VaList) -> c_int;
    #[link_name = "vsprintf"]
    fn host_vsprintf(b: *mut c_char, format: *const c_char, ap: VaList) -> c_int;
}

/// An x87 `long double`, in the 16 bytes it takes as an argument. Rust has no
/// type for it, so it's only ever carried.
#[derive(Clone, Copy)]
#[repr(C, align(16))]
struct Extended([u8; 16]);

#[cfg(target_arch = "x86_64")]
mod sysv {
    use super::*;

    /// The x86-64 System V `va_list`.
    #[repr(C)]
    struct Raw {
        gp_offset: u32,
        fp_offset: u32,
        overflow: *mut c_void,
        saved: *mut c_void,
    }

    const _: () = assert!(size_of::<VaList>() == size_of::<Raw>());
    const _: () = assert!(align_of::<VaList>() == align_of::<Raw>());

    /// `va_arg(ap, long double)`: always in memory, at the next multiple of 16.
    ///
    /// # Safety
    ///
    /// The next argument in `ap` is a `long double`.
    pub unsafe fn next_extended(ap: &mut VaList) -> Extended {
        let raw = std::ptr::from_mut(ap).cast::<Raw>();
        // SAFETY: a `VaList` is the ABI's structure, and the caller says what
        // is next in it.
        unsafe {
            let at = (*raw)
                .overflow
                .map_addr(|a| (a + 15) & !15)
                .cast::<Extended>();
            (*raw).overflow = at.add(1).cast();
            at.read()
        }
    }

    /// `snprintf(buffer, size, format, value)`.
    ///
    /// # Safety
    ///
    /// `buffer` holds `size` bytes and `format` takes one `long double`.
    pub unsafe fn snprintf_extended(
        buffer: *mut c_char,
        size: usize,
        format: *const c_char,
        value: &Extended,
    ) -> c_int {
        let mut value = *value;
        // Both register areas used up: the value is the first in memory.
        let raw = Raw {
            gp_offset: 48,
            fp_offset: 176,
            overflow: (&raw mut value).cast(),
            saved: std::ptr::null_mut(),
        };
        // SAFETY: the ABI's structure, whose one argument outlives the call.
        unsafe {
            host_vsnprintf(
                buffer,
                size,
                format,
                std::mem::transmute::<Raw, VaList>(raw),
            )
        }
    }
}

#[cfg(not(target_arch = "x86_64"))]
mod sysv {
    use super::*;

    pub unsafe fn next_extended(_: &mut VaList) -> Extended {
        unreachable!("`long double` is `double` here")
    }

    pub unsafe fn snprintf_extended(
        _: *mut c_char,
        _: usize,
        _: *const c_char,
        _: &Extended,
    ) -> c_int {
        unreachable!("`long double` is `double` here")
    }
}

impl Extended {
    fn is_nan(&self) -> bool {
        let exponent = u16::from_le_bytes([self.0[8], self.0[9]]) & 0x7fff;
        let mantissa = u64::from_le_bytes(self.0[..8].try_into().expect("eight bytes"));
        exponent == 0x7fff && mantissa << 1 != 0
    }

    fn unsigned(mut self) -> Self {
        self.0[9] &= 0x7f;
        self
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Int,
    Long,
    Pointer,
    Double,
    LongDouble,
}

#[derive(Clone, Copy)]
enum Value {
    Int(c_int),
    Long(i64),
    Pointer(*mut c_void),
    Double(f64),
    LongDouble(Extended),
}

impl Value {
    /// A `*`'s argument.
    fn int(self) -> c_int {
        match self {
            Self::Int(i) => i,
            _ => 0,
        }
    }

    fn is_nan(&self) -> bool {
        match self {
            Self::Double(d) => d.is_nan(),
            Self::LongDouble(d) => d.is_nan(),
            _ => false,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Length {
    None,
    Hh,
    H,
    L,
    Ll,
    BigL,
    J,
    Z,
    T,
}

/// A width or precision.
#[derive(Clone)]
enum Number {
    Absent,
    /// Its digits' place in the format.
    Literal(Range<usize>),
    /// The argument a `*` names.
    Argument(usize),
}

struct Conversion {
    /// From the '%' to one past the conversion character.
    at: Range<usize>,
    flags: Range<usize>,
    width: Number,
    precision: Number,
    length: Length,
    length_text: Range<usize>,
    conv: u8,
    /// The value's index, or `None` for "%%".
    arg: Option<usize>,
}

struct Plan {
    conversions: Vec<Conversion>,
    kinds: Vec<Kind>,
}

fn is_float(conv: u8) -> bool {
    b"aAeEfFgG".contains(&conv)
}

fn kind_of(conv: u8, length: Length) -> Option<Kind> {
    Some(match conv {
        b'd' | b'i' | b'o' | b'u' | b'x' | b'X' => match length {
            Length::None | Length::Hh | Length::H => Kind::Int,
            _ => Kind::Long,
        },
        b'c' | b'C' => Kind::Int,
        b's' | b'S' | b'p' | b'n' => Kind::Pointer,
        _ if is_float(conv) => match length {
            Length::BigL if !LONG_DOUBLE_IS_DOUBLE => Kind::LongDouble,
            _ => Kind::Double,
        },
        _ => return None,
    })
}

/// A scan that allocates nothing, so a format with no floating-point
/// conversion - most of them - costs the host's rendering and no more.
fn has_float_conversion(format: &[u8]) -> bool {
    let mut rest = format;
    while let Some(at) = rest.iter().position(|&b| b == b'%') {
        rest = &rest[at + 1..];
        if let Some(after) = rest.strip_prefix(b"%") {
            rest = after;
            continue;
        }
        let skip = rest
            .iter()
            .take_while(|b| b"0123456789$-+ #'*.hlqLjzt".contains(b))
            .count();
        rest = &rest[skip..];
        if rest.first().is_some_and(|&b| is_float(b)) {
            return true;
        }
    }
    false
}

/// Reads a format. Positional and sequential arguments together are undefined,
/// and the positional form leaves an argument's type to whichever conversion
/// names it.
struct Parser<'a> {
    format: &'a [u8],
    at: usize,
    positional: Option<bool>,
    next: usize,
    kinds: Vec<Option<Kind>>,
}

impl Parser<'_> {
    /// The byte here; 0 at the end, as in C.
    fn peek(&self) -> u8 {
        self.format.get(self.at).copied().unwrap_or(0)
    }

    fn eat(&mut self, byte: u8) -> bool {
        let found = self.peek() == byte;
        self.at += usize::from(found);
        found
    }

    fn digits(&mut self) -> Range<usize> {
        let start = self.at;
        while self.peek().is_ascii_digit() {
            self.at += 1;
        }
        start..self.at
    }

    /// `n$`, as a zero-based index, if one starts here.
    fn position(&mut self) -> Option<usize> {
        let start = self.at;
        if matches!(self.peek(), b'1'..=b'9') {
            let digits = self.digits();
            if self.eat(b'$') {
                let text = std::str::from_utf8(&self.format[digits]).ok()?;
                return Some(text.parse::<usize>().unwrap_or(usize::MAX) - 1);
            }
        }
        self.at = start;
        None
    }

    fn assign(&mut self, position: Option<usize>, kind: Kind) -> Option<usize> {
        /// More than any `NL_ARGMAX`; an index past it is no real format's.
        const MOST: usize = 1 << 16;
        let wants = position.is_some();
        if *self.positional.get_or_insert(wants) != wants {
            return None;
        }
        let at = position.unwrap_or_else(|| {
            self.next += 1;
            self.next - 1
        });
        if at >= MOST {
            return None;
        }
        if self.kinds.len() <= at {
            self.kinds.resize(at + 1, None);
        }
        let slot = &mut self.kinds[at];
        if slot.is_some_and(|known| known != kind) {
            return None;
        }
        *slot = Some(kind);
        Some(at)
    }

    fn number(&mut self) -> Option<Number> {
        if self.eat(b'*') {
            let position = self.position();
            return self.assign(position, Kind::Int).map(Number::Argument);
        }
        Some(Number::Literal(self.digits()))
    }

    fn length(&mut self) -> Length {
        match self.peek() {
            b'h' => {
                self.at += 1;
                if self.eat(b'h') {
                    Length::Hh
                } else {
                    Length::H
                }
            }
            b'l' => {
                self.at += 1;
                if self.eat(b'l') {
                    Length::Ll
                } else {
                    Length::L
                }
            }
            other => {
                let length = match other {
                    b'q' => Length::Ll,
                    b'L' => Length::BigL,
                    b'j' => Length::J,
                    b'z' => Length::Z,
                    b't' => Length::T,
                    _ => return Length::None,
                };
                self.at += 1;
                length
            }
        }
    }

    /// `None` for anything this cannot type, which the host is then left to
    /// render as it would have.
    fn parse(mut self) -> Option<Plan> {
        let mut conversions = vec![];
        while let Some(skip) = self.format[self.at..].iter().position(|&b| b == b'%') {
            let start = self.at + skip;
            self.at = start + 1;
            if self.eat(b'%') {
                conversions.push(Conversion {
                    at: start..self.at,
                    flags: 0..0,
                    width: Number::Absent,
                    precision: Number::Absent,
                    length: Length::None,
                    length_text: 0..0,
                    conv: b'%',
                    arg: None,
                });
                continue;
            }
            let position = self.position();
            let flags = self.at;
            while b"-+ #0'".contains(&self.peek()) {
                self.at += 1;
            }
            let flags = flags..self.at;
            let width = match self.peek() {
                b'*' | b'0'..=b'9' => self.number()?,
                _ => Number::Absent,
            };
            let precision = match self.eat(b'.') {
                true => self.number()?,
                false => Number::Absent,
            };
            let length_at = self.at;
            let length = self.length();
            let length_text = length_at..self.at;
            let conv = self.peek();
            let kind = kind_of(conv, length)?;
            let arg = Some(self.assign(position, kind)?);
            self.at += 1;
            conversions.push(Conversion {
                at: start..self.at,
                flags,
                width,
                precision,
                length,
                length_text,
                conv,
                arg,
            });
        }
        let kinds = self.kinds.into_iter().collect::<Option<Vec<_>>>()?;
        Some(Plan { conversions, kinds })
    }
}

/// # Safety
///
/// `ap`'s arguments are of `kinds`.
unsafe fn fetch(kinds: &[Kind], ap: &VaList) -> Vec<Value> {
    let mut args = ap.clone();
    kinds
        .iter()
        // SAFETY: the caller's obligation.
        .map(|kind| unsafe {
            match kind {
                Kind::Int => Value::Int(args.next_arg::<c_int>()),
                Kind::Long => Value::Long(args.next_arg::<i64>()),
                Kind::Pointer => Value::Pointer(args.next_arg::<*mut c_void>()),
                Kind::Double => Value::Double(args.next_arg::<f64>()),
                Kind::LongDouble => Value::LongDouble(sysv::next_extended(&mut args)),
            }
        })
        .collect()
}

/// `%n`.
///
/// # Safety
///
/// `at` is writable as the type `length` names.
unsafe fn store_count(length: Length, at: *mut c_void, count: usize) {
    // SAFETY: the caller's obligation.
    unsafe {
        match length {
            Length::Hh => at.cast::<i8>().write(count as i8),
            Length::H => at.cast::<i16>().write(count as i16),
            Length::None => at.cast::<c_int>().write(count as c_int),
            _ => at.cast::<i64>().write(count as i64),
        }
    }
}

/// One conversion, as a format of its own: positions dropped, `*` resolved to
/// digits, and for a NaN the flags that would sign it left out.
fn single_format(format: &[u8], c: &Conversion, values: &[Value], unsigned: bool) -> Vec<u8> {
    let mut out = vec![b'%'];
    let flags = format[c.flags.clone()].iter();
    out.extend(flags.filter(|f| !(unsigned && matches!(f, b'+' | b' '))));
    match &c.width {
        Number::Absent => {}
        Number::Literal(digits) => out.extend(&format[digits.clone()]),
        Number::Argument(arg) => {
            let width = values[*arg].int();
            // A negative `*` width is a '-' flag and its magnitude.
            if width < 0 {
                out.push(b'-');
            }
            let magnitude = width.unsigned_abs().min(c_int::MAX as u32);
            out.extend(magnitude.to_string().bytes());
        }
    }
    match &c.precision {
        Number::Absent => {}
        Number::Literal(digits) => {
            out.push(b'.');
            out.extend(&format[digits.clone()]);
        }
        // A negative `*` precision is as if there were none.
        Number::Argument(arg) => {
            let precision = values[*arg].int();
            if precision >= 0 {
                out.push(b'.');
                out.extend(precision.to_string().bytes());
            }
        }
    }
    if !(c.length == Length::BigL && LONG_DOUBLE_IS_DOUBLE) {
        out.extend(&format[c.length_text.clone()]);
    }
    out.extend([c.conv, 0]);
    out
}

/// # Safety
///
/// `value` is what the conversion takes; for `%s`, a C string.
unsafe fn render_one(
    out: &mut Vec<u8>,
    format: &[u8],
    c: &Conversion,
    values: &[Value],
    value: Value,
) -> Option<()> {
    let nan = value.is_nan();
    let value = match value {
        Value::Double(d) if nan => Value::Double(d.abs()),
        Value::LongDouble(d) if nan => Value::LongDouble(d.unsigned()),
        other => other,
    };
    let format = single_format(format, c, values, nan);
    let f = format.as_ptr().cast::<c_char>();
    // SAFETY: a format of one conversion with its own argument, and the
    // caller's obligation.
    let render = |at: *mut c_char, size: usize| unsafe {
        match &value {
            Value::Int(v) => libc::snprintf(at, size, f, *v),
            Value::Long(v) => libc::snprintf(at, size, f, *v),
            Value::Pointer(v) => libc::snprintf(at, size, f, *v),
            Value::Double(v) => libc::snprintf(at, size, f, *v),
            Value::LongDouble(v) => sysv::snprintf_extended(at, size, f, v),
        }
    };
    let n = usize::try_from(render(std::ptr::null_mut(), 0)).ok()?;
    let from = out.len();
    out.resize(from + n + 1, 0);
    render(out[from..].as_mut_ptr().cast(), n + 1);
    out.truncate(from + n);
    Some(())
}

/// # Safety
///
/// As [`render_one`], for every conversion.
unsafe fn render(format: &[u8], plan: &Plan, values: &[Value]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(format.len() + 64);
    let mut literal = 0;
    for c in &plan.conversions {
        out.extend(&format[literal..c.at.start]);
        literal = c.at.end;
        match c.arg.map(|arg| values[arg]) {
            None => out.push(b'%'),
            // SAFETY: the caller's obligation.
            Some(Value::Pointer(at)) if c.conv == b'n' => unsafe {
                store_count(c.length, at, out.len());
            },
            // SAFETY: the caller's obligation.
            Some(value) => unsafe { render_one(&mut out, format, c, values, value)? },
        }
    }
    out.extend(&format[literal..]);
    Some(out)
}

/// `format` as Darwin renders it, if that isn't how the host does; `Err` once
/// that has failed, with `errno` set.
///
/// # Safety
///
/// `format` is a C string that `ap` matches.
unsafe fn darwin_rendering(format: *const c_char, ap: &VaList) -> Option<Result<Vec<u8>, ()>> {
    // SAFETY: the caller's obligation.
    let format = unsafe { CStr::from_ptr(format) }.to_bytes();
    if !has_float_conversion(format) {
        return None;
    }
    let parser = Parser {
        format,
        at: 0,
        positional: None,
        next: 0,
        kinds: vec![],
    };
    let plan = parser.parse()?;
    // SAFETY: the kinds are what the format says of its arguments.
    let values = unsafe { fetch(&plan.kinds, ap) };
    let mut floats = plan.conversions.iter().filter(|c| is_float(c.conv));
    let differs = |c: &Conversion| {
        // A `%Lf` the host would render reading its own, wider `long double`.
        LONG_DOUBLE_IS_DOUBLE && c.length == Length::BigL
            || c.arg.is_some_and(|arg| values[arg].is_nan())
    };
    if !floats.any(differs) {
        return None;
    }
    // SAFETY: the caller's obligation.
    let Some(out) = (unsafe { render(format, &plan, &values) }) else {
        return Some(Err(()));
    };
    if out.len() > c_int::MAX as usize {
        // SAFETY: this thread's own `errno`.
        #[cfg(target_os = "linux")]
        unsafe {
            *libc::__errno_location() = libc::EOVERFLOW;
        }
        return Some(Err(()));
    }
    Some(Ok(out))
}

/// `vasprintf`, the result from this host's `malloc`.
///
/// # Safety
///
/// `out` is writable and `ap` matches `format`.
pub(crate) unsafe fn vasprintf(out: *mut *mut c_char, format: *const c_char, ap: VaList) -> c_int {
    // SAFETY: the caller's obligations.
    unsafe {
        let text = match darwin_rendering(format, &ap) {
            None => return host_vasprintf(out, format, ap),
            Some(text) => text,
        };
        *out = std::ptr::null_mut();
        let Ok(text) = text else { return -1 };
        let block = libc::malloc(text.len() + 1).cast::<u8>();
        if block.is_null() {
            return -1;
        }
        block.copy_from_nonoverlapping(text.as_ptr(), text.len());
        block.add(text.len()).write(0);
        *out = block.cast();
        text.len() as c_int
    }
}

/// # Safety
///
/// `buffer` holds `size` bytes and `ap` matches `format`.
pub(crate) unsafe fn vsnprintf(
    buffer: *mut c_char,
    size: usize,
    format: *const c_char,
    ap: VaList,
) -> c_int {
    // SAFETY: the caller's obligations.
    unsafe {
        let text = match darwin_rendering(format, &ap) {
            None => return host_vsnprintf(buffer, size, format, ap),
            Some(Ok(text)) => text,
            Some(Err(())) => return -1,
        };
        if size > 0 {
            let copied = text.len().min(size - 1);
            buffer
                .cast::<u8>()
                .copy_from_nonoverlapping(text.as_ptr(), copied);
            buffer.add(copied).write(0);
        }
        text.len() as c_int
    }
}

/// # Safety
///
/// `buffer` holds the rendering and `ap` matches `format`.
pub(crate) unsafe fn vsprintf(buffer: *mut c_char, format: *const c_char, ap: VaList) -> c_int {
    // SAFETY: the caller's obligations.
    unsafe {
        match darwin_rendering(format, &ap) {
            None => host_vsprintf(buffer, format, ap),
            Some(Ok(text)) => {
                buffer
                    .cast::<u8>()
                    .copy_from_nonoverlapping(text.as_ptr(), text.len());
                buffer.add(text.len()).write(0);
                text.len() as c_int
            }
            Some(Err(())) => -1,
        }
    }
}

/// # Safety
///
/// `ap` matches `format`.
pub(crate) unsafe fn vdprintf(fd: c_int, format: *const c_char, ap: VaList) -> c_int {
    let mut rendered = std::ptr::null_mut();
    // SAFETY: a live slot and the caller's obligation; the block is freed once.
    unsafe {
        let n = vasprintf(&raw mut rendered, format, ap);
        if n < 0 {
            return -1;
        }
        let mut done = 0;
        while done < n as usize {
            let put = libc::write(fd, rendered.add(done).cast(), n as usize - done);
            if put < 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
                continue;
            }
            if put <= 0 {
                libc::free(rendered.cast());
                return -1;
            }
            done += put as usize;
        }
        libc::free(rendered.cast());
        n
    }
}

#[cfg(all(test, target_arch = "x86_64"))]
mod tests {
    use super::*;

    #[expect(improper_ctypes_definitions, reason = "only called from Rust")]
    unsafe extern "C" fn text(size: usize, format: *const c_char, args: ...) -> String {
        let mut b = vec![0u8; size];
        // SAFETY: a buffer of that size, and the test's own arguments.
        let n = unsafe { vsnprintf(b.as_mut_ptr().cast(), size, format, args) };
        assert!((n as usize) < size);
        b.truncate(n as usize);
        String::from_utf8(b).unwrap()
    }

    /// 1.5, and a NaN with its sign set, as x87 has them.
    const ONE_AND_A_HALF: Extended =
        Extended([0, 0, 0, 0, 0, 0, 0, 0xc0, 0xff, 0x3f, 0, 0, 0, 0, 0, 0]);
    const NEGATIVE_NAN: Extended =
        Extended([0, 0, 0, 0, 0, 0, 0, 0xc0, 0xff, 0xff, 0, 0, 0, 0, 0, 0]);

    /// `%Lf` through a list made by hand, as Rust can't pass one.
    #[test]
    fn long_doubles_are_read_and_rendered() {
        let mut b = [0u8; 32];
        for (value, said) in [(ONE_AND_A_HALF, &b"1.50"[..]), (NEGATIVE_NAN, b"-nan")] {
            // SAFETY: a buffer of that size and a format of one `long double`.
            let n = unsafe {
                sysv::snprintf_extended(b.as_mut_ptr().cast(), b.len(), c"%.2Lf".as_ptr(), &value)
            };
            assert_eq!(&b[..n as usize], said);
        }
        assert!(NEGATIVE_NAN.is_nan() && !ONE_AND_A_HALF.is_nan());
        let format = b"[%+.2Lf]";
        let parser = Parser {
            format,
            at: 0,
            positional: None,
            next: 0,
            kinds: vec![],
        };
        let plan = parser.parse().unwrap();
        assert!(plan.kinds == [Kind::LongDouble]);
        // SAFETY: the value the format takes.
        let said = unsafe { render(format, &plan, &[Value::LongDouble(NEGATIVE_NAN)]) };
        assert_eq!(said.unwrap(), b"[nan]");
    }

    #[test]
    fn widths_and_precisions_from_arguments() {
        let nan = -f64::NAN;
        // SAFETY: arguments that match each format.
        unsafe {
            assert_eq!(text(64, c"%*f|".as_ptr(), -6 as c_int, nan), "nan   |");
            assert_eq!(
                text(64, c"%f %.*f".as_ptr(), nan, -1 as c_int, 0.5f64),
                "nan 0.500000"
            );
            assert_eq!(
                text(64, c"%f %.*s".as_ptr(), nan, 2 as c_int, c"abc".as_ptr()),
                "nan ab"
            );
            assert_eq!(
                text(64, c"%f %lld %hhd".as_ptr(), nan, i64::MIN, 300 as c_int),
                format!("nan {} 44", i64::MIN)
            );
            // Not one we can type: the host's own rendering.
            assert_eq!(text(64, c"%f".as_ptr(), 1.0f64), "1.000000");
        }
    }
}
