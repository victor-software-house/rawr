//! Reclaim freed heap pages back to the operating system.
//!
//! When a window hibernates or the daemon evicts cached transcript readings,
//! the platform allocator may keep freed pages dirty in its magazines. Calling
//! [`reclaim`] asks the allocator to release those pages to the kernel.

/// Asks the platform allocator to return unused pages to the operating system.
pub(crate) fn reclaim() {
    reclaim_platform();
}

#[cfg(target_os = "macos")]
#[expect(
    unsafe_code,
    reason = "macOS exposes allocator page reclamation only through libmalloc's C symbol"
)]
fn reclaim_platform() {
    use std::ffi::c_void;
    use std::ptr;

    unsafe extern "C" {
        fn malloc_zone_pressure_relief(zone: *mut c_void, goal: usize) -> usize;
    }

    // SAFETY: Passing a null zone asks libmalloc to relieve memory pressure
    // across all registered zones with a goal of 0 (reclaim all eligible free
    // pages). The function is thread-safe and has no preconditions.
    let _ = unsafe { malloc_zone_pressure_relief(ptr::null_mut(), 0) };
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
#[expect(
    unsafe_code,
    reason = "glibc exposes heap trimming only through malloc_trim"
)]
fn reclaim_platform() {
    use std::ffi::c_int;

    unsafe extern "C" {
        fn malloc_trim(pad: usize) -> c_int;
    }

    // SAFETY: `malloc_trim(0)` releases free memory from the top of the heap
    // back to the kernel. It is thread-safe and has no preconditions.
    let _ = unsafe { malloc_trim(0) };
}

#[cfg(not(any(target_os = "macos", all(target_os = "linux", target_env = "gnu"))))]
const fn reclaim_platform() {}

#[cfg(test)]
mod tests {
    use super::reclaim;

    #[test]
    fn reclaim_runs_without_error() {
        let scratch = vec![0_u8; 64 * 1024];
        drop(scratch);
        reclaim();
    }
}
