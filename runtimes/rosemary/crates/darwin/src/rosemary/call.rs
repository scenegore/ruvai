use std::ffi::VaList;

use crate::syscall::ScopedHostSyscallContext;

/// The most arguments a host call may have.
const MOST: usize = 24;

#[rustfmt::skip]
type HostCall = unsafe extern "C" fn(usize, usize, usize, usize, usize, usize, usize, usize, usize, usize, usize, usize, usize, usize, usize, usize, usize, usize, usize, usize, usize, usize, usize, usize) -> usize;

/// Call the host function at `addr` with word-sized integer arguments, without
/// system call interposition getting in the way.
///
/// # Safety
///
/// `addr` must be a host function taking `args.len()` word-sized integer
/// arguments and returning a word-sized integer (or nothing).
pub unsafe fn call_host(addr: usize, args: &[usize]) -> usize {
    let _savior = ScopedHostSyscallContext::new();
    assert!(
        args.len() <= MOST,
        "a host call with {} arguments",
        args.len()
    );
    let mut a = [0; MOST];
    a[..args.len()].copy_from_slice(args);
    // SAFETY: the caller's obligation. The words past its own arguments are
    // ones the callee doesn't read; it's the caller that takes them away.
    unsafe {
        let host = std::mem::transmute::<usize, HostCall>(addr);
        host(
            a[0], a[1], a[2], a[3], a[4], a[5], a[6], a[7], a[8], a[9], a[10], a[11], a[12], a[13],
            a[14], a[15], a[16], a[17], a[18], a[19], a[20], a[21], a[22], a[23],
        )
    }
}

crate::variadic! {
    /// `usize rosemary_host_call_trampoline(usize addr, usize argcount, ...)`, the
    /// native backend's entry point; the emulated backend reads the guest's
    /// variadic tail itself and calls [`call_host`].
    ///
    /// # Safety
    ///
    /// Highly dangerous. Heavily review all code using this function.
    fn rosemary_host_call_trampoline(addr: usize, argcount: usize) -> usize => host_call_list;
}

/// [`rosemary_host_call_trampoline`]'s `argcount` words, as a `va_list`.
unsafe extern "C" fn host_call_list(addr: usize, argcount: usize, mut args: VaList) -> usize {
    let copied_args: Vec<usize> = (0..argcount)
        .map(|_| unsafe { args.next_arg::<usize>() })
        .collect();
    unsafe { call_host(addr, &copied_args) }
}

exports::exports! {
    functions {
        "rosemary_host_call_trampoline" => rosemary_host_call_trampoline,
    }
}

#[cfg(test)]
mod tests {
    extern "C" fn ten(
        a: usize,
        b: usize,
        c: usize,
        d: usize,
        e: usize,
        f: usize,
        g: usize,
        h: usize,
        i: usize,
        j: usize,
    ) -> usize {
        [a, b, c, d, e, f, g, h, i, j]
            .iter()
            .fold(0, |all, n| all * 10 + n)
    }

    #[test]
    fn arguments_reach_registers_and_stack() {
        extern "C" fn none() -> usize {
            7
        }
        // SAFETY: functions of as many words as are passed.
        unsafe {
            assert_eq!(
                super::call_host(ten as *const () as usize, &[1, 2, 3, 4, 5, 6, 7, 8, 9, 0]),
                1_234_567_890
            );
            assert_eq!(super::call_host(none as *const () as usize, &[]), 7);
        }
    }
}
