// SPDX-License-Identifier: BUSL-1.1
//! Reads a graphics card's memory.
//!
//! A processor doesn't keep what it reads there, so each read goes to the card by itself: one of a byte takes as long
//! as one of 32. The kernel copies such memory a byte at a time on many computers, so it is read here, by the widest
//! reads there are.
//!
//! The memory can go with its card, and the kernel ends a program that reaches for it then. So another process reads
//! it, which has the program's memory and descriptors, and not copies of them: a copy would keep open what the
//! program closes meanwhile, and take longer the more memory the program has.

use std::fs::File;
use std::io::{Error, Result, Write};
use std::mem::MaybeUninit;
use std::os::fd::{FromRawFd, OwnedFd};
use std::os::unix::fs::FileExt;
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};

use memmap2::{Mmap, MmapOptions};

/// The widest read there is, in bytes. Each is of a multiple of it.
const WIDEST: usize = 32;

/// Copies `length` bytes of `memory`, from `first`.
pub fn copy(memory: &OwnedFd, first: usize, length: usize) -> Result<Vec<u8>> {
    // SAFETY: the memory is only read, by the kernel and by a process that may be ended for it. What the card draws
    // meanwhile can only leave part of two pictures in the copy.
    #[allow(unsafe_code)]
    let map = unsafe { MmapOptions::new().len(first + length).map(memory) }?;
    match by_process(Way::widest(), &map, first) {
        Some(bytes) => Ok(bytes),
        // No process could be started, or it was ended. The kernel's own way is slow, and says why if it can't either.
        None => by_kernel(&map[first..]),
    }
}

/// Writes it to a file and reads it back.
fn by_kernel(memory: &[u8]) -> Result<Vec<u8>> {
    // SAFETY: the name is a C string, and what is given back is a new file of this program's.
    #[allow(unsafe_code)]
    let mut file = unsafe {
        let file = libc::memfd_create(c"display".as_ptr(), libc::MFD_CLOEXEC);
        if file < 0 {
            return Err(Error::last_os_error());
        }
        File::from_raw_fd(file)
    };
    file.write_all(memory)?;
    let mut bytes = vec![0; memory.len()];
    file.read_exact_at(&mut bytes, 0)?;
    Ok(bytes)
}

/// What the other process is to do.
struct Job {
    way: Way,
    from: *const u8,
    to: *mut u8,
    length: usize,
    is_done: AtomicBool,
}

/// Has another process copy all from `first` on. None if it doesn't.
fn by_process(way: Way, map: &Mmap, first: usize) -> Option<Vec<u8>> {
    /// Far more than it uses, with room for the kernel to say that a signal came.
    const STACK: usize = 1 << 16;
    // It has the memory, descriptors and folder of this program, which waits for it. No signal says that it ended,
    // and no one who waits for any process as is usual is told of it.
    const SHARES: libc::c_int =
        libc::CLONE_VM | libc::CLONE_VFORK | libc::CLONE_FILES | libc::CLONE_FS;
    let before = first % WIDEST;
    let from = &map[first - before..];
    let mut bytes = vec![0u8; from.len()];
    let mut stack = vec![0u128; STACK / size_of::<u128>()];
    let job = Job {
        way,
        from: from.as_ptr(),
        to: bytes.as_mut_ptr(),
        length: from.len(),
        is_done: AtomicBool::new(false),
    };
    // SAFETY: this thread waits until the process has ended, so all that is borrowed outlives it, and it has this
    // thread's own memory to itself. It starts with every signal that a program can handle kept from it, so none of the program's handlers
    // runs in it, and this thread gets its own back after.
    #[allow(unsafe_code)]
    unsafe {
        let (mut all, mut own) = (MaybeUninit::uninit(), MaybeUninit::uninit());
        libc::sigfillset(all.as_mut_ptr());
        libc::pthread_sigmask(libc::SIG_SETMASK, all.as_ptr(), own.as_mut_ptr());
        let top = stack.as_mut_ptr_range().end.cast();
        let process = libc::clone(read, top, SHARES, (&raw const job).cast_mut().cast());
        while process > 0
            && libc::waitpid(process, ptr::null_mut(), libc::__WALL) < 0
            && Error::last_os_error().raw_os_error() == Some(libc::EINTR)
        {}
        libc::pthread_sigmask(libc::SIG_SETMASK, own.as_ptr(), ptr::null_mut());
    }
    job.is_done.load(Ordering::Acquire).then(|| {
        bytes.drain(..before);
        bytes
    })
}

/// All that the other process does, which is to call into the kernel and copy.
extern "C" fn read(job: *mut libc::c_void) -> libc::c_int {
    /// The kernel's own way to end a process that reaches for memory that has gone can end each that has the same.
    extern "C" fn end(_signal: libc::c_int) {
        // SAFETY: it ends only the process that calls it.
        #[allow(unsafe_code)]
        unsafe {
            libc::_exit(1)
        }
    }
    // SAFETY: the job outlives this process, and the memory it is of is good for its length, or the kernel says by a
    // signal that it isn't. What becomes of signals is each process's own.
    #[allow(unsafe_code)]
    unsafe {
        // It would else have the program's descriptors for a while after that was ended.
        libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
        let mut gone = MaybeUninit::uninit();
        libc::sigemptyset(gone.as_mut_ptr());
        for signal in [libc::SIGBUS, libc::SIGSEGV] {
            libc::signal(signal, end as *const () as libc::sighandler_t);
            libc::sigaddset(gone.as_mut_ptr(), signal);
        }
        libc::sigprocmask(libc::SIG_UNBLOCK, gone.as_ptr(), ptr::null_mut());
        let job = &*job.cast::<Job>();
        job.way.copy(job.from, job.to, job.length);
        job.is_done.store(true, Ordering::Release);
        libc::_exit(0)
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
        for (first, length) in [(0, 20_000), (0, 1), (5, 40), (33, 64), (4099, 9001)] {
            let there = &bytes[first..first + length];
            // SAFETY: no one writes to it.
            #[allow(unsafe_code)]
            let map = unsafe { MmapOptions::new().len(first + length).map(&memory) };
            let map = map.expect("mapped");
            for way in Way::all() {
                let copied = by_process(way, &map, first).expect("copied");
                assert!(copied == there, "{way:?} {first} {length}");
            }
            assert!(by_kernel(&map[first..]).expect("copied") == there);
        }
    }

    /// As that of a card that is taken out.
    #[test]
    fn memory_that_goes_away_ends_the_read_and_not_the_program() {
        let memory = memory(&[7; 5000]);
        let why = copy(&memory, 0, 100_000).expect_err("most of it isn't there");
        assert_eq!(why.raw_os_error(), Some(libc::EFAULT));
        assert_eq!(copy(&memory, 0, 5000).expect("copied"), [7; 5000]);
    }

    #[test]
    fn what_can_not_be_mapped_says_why() {
        let nothing = File::open("/dev/null").expect("it is there").into();
        let why = copy(&nothing, 0, 100).expect_err("it holds nothing");
        assert_eq!(why.raw_os_error(), Some(libc::ENODEV));
    }
}
