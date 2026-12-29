//! What lets one Linux build of kleene run on glibc 2.28 (RHEL 8, Ubuntu 20.04, Debian 12) and every newer glibc.
//!
//! The voice's ONNX Runtime comes built by GCC 14 against glibc 2.38, and asks for what only those have. On an
//! older glibc kleene would not link, so kleene defines them itself, each so it is right on every glibc:
//!
//! - `__libc_single_threaded` (glibc 2.32): read by the C++ library to skip atomic operations while a process has
//!   one thread. Here it is 0, "there may be threads", so the atomic path is always taken. On a newer glibc this
//!   definition is the one the process uses, and glibc writes to it when a thread starts: writable memory (an
//!   atomic), never a constant.
//! - `__isoc23_strtol`, `__isoc23_strtoll`, `__isoc23_strtoul`, `__isoc23_strtoull` (glibc 2.38): C23's `strtol`,
//!   which also reads a `0b` prefix in base 0 or 2. Here they are the C library's own `strtol`: ONNX Runtime reads
//!   decimal numbers of its models with them.
//!
//! `__cxa_call_terminate` (GCC 14) comes from the C++ library GCC 14 links into the program itself.

#[cfg(all(target_os = "linux", target_env = "gnu"))]
mod defined {
    use std::ffi::{c_char, c_int, c_long, c_longlong, c_ulong, c_ulonglong};

    #[unsafe(no_mangle)]
    #[allow(non_upper_case_globals)]
    pub static __libc_single_threaded: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

    unsafe extern "C" {
        /// The C library's own, which `__isoc23_strtol` stands for.
        fn strtol(text: *const c_char, end: *mut *mut c_char, base: c_int) -> c_long;
        /// The C library's own, which `__isoc23_strtoll` stands for.
        fn strtoll(text: *const c_char, end: *mut *mut c_char, base: c_int) -> c_longlong;
        /// The C library's own, which `__isoc23_strtoul` stands for.
        fn strtoul(text: *const c_char, end: *mut *mut c_char, base: c_int) -> c_ulong;
        /// The C library's own, which `__isoc23_strtoull` stands for.
        fn strtoull(text: *const c_char, end: *mut *mut c_char, base: c_int) -> c_ulonglong;
    }

    /// # Safety
    /// As `strtol`: `text` a C string, `end` null or writable.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn __isoc23_strtol(text: *const c_char, end: *mut *mut c_char, base: c_int) -> c_long {
        unsafe { strtol(text, end, base) }
    }

    /// # Safety
    /// As `strtoll`.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn __isoc23_strtoll(text: *const c_char, end: *mut *mut c_char, base: c_int) -> c_longlong {
        unsafe { strtoll(text, end, base) }
    }

    /// # Safety
    /// As `strtoul`.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn __isoc23_strtoul(text: *const c_char, end: *mut *mut c_char, base: c_int) -> c_ulong {
        unsafe { strtoul(text, end, base) }
    }

    /// # Safety
    /// As `strtoull`.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn __isoc23_strtoull(text: *const c_char, end: *mut *mut c_char, base: c_int) -> c_ulonglong {
        unsafe { strtoull(text, end, base) }
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn the_c23_numbers_are_read_as_the_c_library_reads_them() {
            let mut end = std::ptr::null_mut();
            let text = c"1234 rest";
            let n = unsafe { super::__isoc23_strtoll(text.as_ptr(), &raw mut end, 10) };
            assert_eq!(n, 1234);
            assert_eq!(unsafe { end.offset_from(text.as_ptr()) }, 4);
            assert_eq!(unsafe { super::__isoc23_strtoull(c"ff".as_ptr(), std::ptr::null_mut(), 16) }, 255);
        }
    }
}
