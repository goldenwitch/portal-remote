// SPDX-License-Identifier: BUSL-1.1
//! Reads a graphics card's memory.
//!
//! A processor doesn't keep what it reads there, so each read goes to the card by itself: one of a byte takes as long
//! as one of 32. The kernel copies such memory a byte at a time on many computers, so it is read here, by the widest
//! reads there are.
//!
//! The memory can go with its card, and the kernel ends a program that reaches for it then. So it is another process
//! that reads it, which can be ended.

use std::io::{Error, Result};
use std::os::fd::{AsRawFd, OwnedFd};
use std::ptr;
use std::sync::atomic::{AtomicI32, Ordering};

/// The widest read there is, in bytes. Each is of a multiple of it.
const WIDEST: usize = 32;

/// Where in the memory both processes have what is read starts, behind how it went.
const HEAD: usize = 64;

/// How it went: this, a number of the kernel's for what failed, or nothing yet.
const DONE: i32 = -1;

/// Copies `length` bytes of `memory`, from `first`.
pub fn copy(memory: &OwnedFd, first: usize, length: usize) -> Result<Vec<u8>> {
    copy_by(Way::widest(), memory, first, length)
}

fn copy_by(way: Way, memory: &OwnedFd, first: usize, length: usize) -> Result<Vec<u8>> {
    let before = first % WIDEST;
    let shared = Shared::new(HEAD + before + length)?;
    let memory = memory.as_raw_fd();
    // SAFETY: the new process does nothing but calls into the kernel and copying, which is all that one made from a
    // program of several threads may do. It reads as far as was mapped, and writes as far as `shared` goes, which is
    // its own as well. By the first call it ends with this program, and by the next two at once and without a trace
    // where the memory can't be reached.
    #[allow(unsafe_code)]
    let process = unsafe {
        let process = libc::fork();
        if process == 0 {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
            libc::prctl(libc::PR_SET_DUMPABLE, 0);
            libc::signal(libc::SIGBUS, libc::SIG_DFL);
            let (read, all) = (libc::PROT_READ, first + length);
            let from = libc::mmap(ptr::null_mut(), all, read, libc::MAP_SHARED, memory, 0);
            let how = if from == libc::MAP_FAILED {
                *libc::__errno_location()
            } else {
                let from = from.cast::<u8>().add(first - before);
                way.copy(from, shared.start.add(HEAD), before + length);
                DONE
            };
            shared.how().store(how, Ordering::Release);
            libc::_exit(0);
        }
        process
    };
    if process < 0 {
        return Err(Error::last_os_error());
    }
    wait(process);
    match shared.how().load(Ordering::Acquire) {
        DONE => Ok(shared.bytes()[HEAD + before..].to_vec()),
        0 => Err(Error::other("its memory went away as it was read")),
        why => Err(Error::from_raw_os_error(why)),
    }
}

/// Waits for a process to end. That it has can be someone else's to know, in a program that waits for any.
fn wait(process: libc::pid_t) {
    loop {
        // SAFETY: nothing is written, as no status is asked for.
        #[allow(unsafe_code)]
        let ended = unsafe { libc::waitpid(process, ptr::null_mut(), 0) };
        if ended >= 0 || Error::last_os_error().raw_os_error() != Some(libc::EINTR) {
            return;
        }
    }
}

/// Memory that both processes have.
struct Shared {
    start: *mut u8,
    length: usize,
}

impl Shared {
    fn new(length: usize) -> Result<Self> {
        let (both, how) = (
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_SHARED | libc::MAP_ANONYMOUS,
        );
        // SAFETY: it is new memory, wherever the kernel finds room.
        #[allow(unsafe_code)]
        let start = unsafe { libc::mmap(ptr::null_mut(), length, both, how, -1, 0) };
        if start == libc::MAP_FAILED {
            return Err(Error::last_os_error());
        }
        let start = start.cast();
        Ok(Self { start, length })
    }

    fn how(&self) -> &AtomicI32 {
        // SAFETY: a page starts where a number may, the memory is as long as this, and both only reach for it so.
        #[allow(unsafe_code)]
        unsafe {
            AtomicI32::from_ptr(self.start.cast())
        }
    }

    /// All of it, once the other process has ended.
    fn bytes(&self) -> &[u8] {
        // SAFETY: it is this long, starts as nothing but zeros, and no one writes to it any more.
        #[allow(unsafe_code)]
        unsafe {
            std::slice::from_raw_parts(self.start, self.length)
        }
    }
}

impl Drop for Shared {
    fn drop(&mut self) {
        // SAFETY: it was mapped with this length, and nothing that is borrowed of it is left.
        #[allow(unsafe_code)]
        unsafe {
            libc::munmap(self.start.cast(), self.length)
        };
    }
}

/// How wide the reads are.
#[derive(Clone, Copy, Debug)]
enum Way {
    /// 32 bytes, and 16, by the reads made for such memory.
    #[cfg(target_arch = "x86_64")]
    Avx2,
    #[cfg(target_arch = "x86_64")]
    Sse41,
    /// 8 bytes, which any processor can.
    Plain,
}

impl Way {
    /// Those that this processor can, the widest first.
    fn all() -> impl Iterator<Item = Self> {
        [
            #[cfg(target_arch = "x86_64")]
            is_x86_feature_detected!("avx2").then_some(Self::Avx2),
            #[cfg(target_arch = "x86_64")]
            is_x86_feature_detected!("sse4.1").then_some(Self::Sse41),
            Some(Self::Plain),
        ]
        .into_iter()
        .flatten()
    }

    fn widest() -> Self {
        Self::all().next().unwrap_or(Self::Plain)
    }

    /// Copies `length` bytes.
    ///
    /// # Safety
    ///
    /// The processor can read this way, `from` is a multiple of [`WIDEST`], and both are good for `length` bytes.
    #[allow(unsafe_code)]
    unsafe fn copy(self, from: *const u8, to: *mut u8, length: usize) {
        let wide = length - length % WIDEST;
        // SAFETY: as this function's own. What is left after the last wide read is read a byte at a time.
        unsafe {
            match self {
                #[cfg(target_arch = "x86_64")]
                Self::Avx2 => avx2(from, to, wide),
                #[cfg(target_arch = "x86_64")]
                Self::Sse41 => sse41(from, to, wide),
                Self::Plain => {
                    for at in (0..wide).step_by(8) {
                        let read = from.add(at).cast::<u64>().read_volatile();
                        to.add(at).cast::<u64>().write_unaligned(read);
                    }
                }
            }
            for at in wide..length {
                to.add(at).write(from.add(at).read_volatile());
            }
        }
    }
}

/// # Safety
///
/// As [`Way::copy`], for a `length` that is a multiple of [`WIDEST`].
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[allow(unsafe_code)]
unsafe fn avx2(from: *const u8, to: *mut u8, length: usize) {
    use std::arch::x86_64::{_mm_mfence, _mm256_storeu_si256, _mm256_stream_load_si256};
    // SAFETY: as this function's own.
    unsafe {
        // What was written before is seen by these reads only from here on.
        _mm_mfence();
        for at in (0..length).step_by(32) {
            let read = _mm256_stream_load_si256(from.add(at).cast());
            _mm256_storeu_si256(to.add(at).cast(), read);
        }
    }
}

/// # Safety
///
/// As [`Way::copy`], for a `length` that is a multiple of [`WIDEST`].
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "sse4.1")]
#[allow(unsafe_code)]
unsafe fn sse41(from: *const u8, to: *mut u8, length: usize) {
    use std::arch::x86_64::{_mm_mfence, _mm_storeu_si128, _mm_stream_load_si128};
    // SAFETY: as this function's own.
    unsafe {
        _mm_mfence();
        for at in (0..length).step_by(16) {
            let read = _mm_stream_load_si128(from.add(at).cast());
            _mm_storeu_si128(to.add(at).cast(), read);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs::File;
    use std::io::Write;
    use std::os::fd::FromRawFd;

    use super::*;

    /// Memory that holds `bytes`, as a driver gives it.
    fn memory(bytes: &[u8]) -> OwnedFd {
        // SAFETY: the name is a C string, and what is given back is a new file of this program's.
        #[allow(unsafe_code)]
        let mut file = unsafe {
            let file = libc::memfd_create(c"memory".as_ptr(), libc::MFD_CLOEXEC);
            assert!(file >= 0);
            File::from_raw_fd(file)
        };
        file.write_all(bytes).expect("written");
        file.into()
    }

    #[test]
    fn what_is_copied_is_what_there_is() {
        let bytes: Vec<u8> = (0..20_000u32).map(|n| (n * n / 7) as u8).collect();
        let memory = memory(&bytes);
        for way in Way::all() {
            for (first, length) in [(0, 20_000), (0, 1), (5, 40), (33, 64), (4099, 9001)] {
                let copied = copy_by(way, &memory, first, length).expect("copied");
                assert!(
                    copied == bytes[first..first + length],
                    "{way:?} {first} {length}"
                );
            }
        }
    }

    /// As that of a card that is taken out.
    #[test]
    fn memory_that_goes_away_ends_the_read_and_not_the_program() {
        let memory = memory(&[7; 5000]);
        assert!(copy(&memory, 0, 100_000).is_err());
        assert_eq!(copy(&memory, 0, 5000).expect("copied"), [7; 5000]);
    }

    #[test]
    fn what_can_not_be_mapped_says_why() {
        let nothing = File::open("/dev/null").expect("it is there").into();
        let why = copy(&nothing, 0, 100).expect_err("it holds nothing");
        assert_eq!(why.raw_os_error(), Some(libc::ENODEV));
    }
}
